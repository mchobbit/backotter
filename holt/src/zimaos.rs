//! `ZimaOS` 1.8 (docs/design/zimaos.md): how to tell a system is `ZimaOS`,
//! which of its partitions a backup takes raw, and what the dump records of
//! it (boot.zimaos).  The dump side; load's is `load::zimaos`, and the
//! supported-OS row (`crate::osrel`, 1.8.x only) came with it.
//!
//! The installer lays out one GPT disk, eight partitions with fixed names,
//! types and PARTUUIDs (`NAMES`, `TYPES`, `GUIDS`; genimage-efi.cfg's):
//! p1 casaos-boot (FAT, serial 5A49-4D41: GRUB, GRUB.CFG, grubenv), p2 and
//! p4 the slots' kernels (squashfs images), p3 and p5 the slots' systems
//! (squashfs, the running `/`), p6 casaos-bootstate, p7 casaos-overlay
//! (ext4: the /etc overlay's `upper_etc`, `work_etc`, zimaos-etc-overlay's
//! `.etc-state`, and the binds of var/lib/rauc and var/lib/zerotier-one),
//! p8 casaos-data (ext4: `/var/lib/casaos_data`, bound at /DATA, and binds of
//! its hidden directories at /var/log, /var/lib/docker, /opt, /media...).
//! `/` is p3's (or p5's) squashfs, /etc an overlay, /var a tmpfs.  GRUB.CFG
//! and init find the system by PARTUUID, mnt-boot.mount p1 by its FAT label.
//!
//! - **Raw** (`mark`, through `crate::rawpart::mark_with`): p1-p6 by name,
//!   type and fixed PARTUUID, byte for byte (p1's grubenv, GRUB files and
//!   FAT serial; the slots; the empty slot B and bootstate kept as they
//!   are, not zeroed); p7 too in an offline dump (`dump --disk`), where a
//!   raw copy keeps zimaos-etc-overlay's inode record, so the first
//!   restored boot doesn't rebuild /etc.  No squashfs prober: the rule goes
//!   by name, so no other system's dump changes.
//! - **Files**: the backup's tree is p7 at /mnt/overlay (live only) and p8
//!   at `/var/lib/casaos_data`, where `ZimaOS` mounts them; no `/`.  The
//!   aliases (/DATA, and the binds of p7's and p8's directories) are not
//!   sources of their own, so nothing is read twice.  The upper's whiteouts
//!   (0:0 character devices) and `trusted.overlay.*` xattrs are plain files
//!   and attributes on p7, kept by the archiver as they are (as Puppy's,
//!   `crate::puppy`).
//! - **Refused** (boot.zimaos.refusals): a disk not laid out as the
//!   installer's eight; `ZimaOS`'s fixed PARTUUIDs on a second disk (init's
//!   `get_device` needs exactly one; offline, any disk of the rescue system,
//!   not only those given to `dump --disk`); p1 mounted read-write (a live
//!   dump needs /mnt/boot remounted read-only: `BackShot1` does it); p2-p6
//!   mounted read-write (read-only, as `/` or the other slot's squashfs
//!   zimaos-etc-overlay mounts, is fine), or anything held by device-mapper
//!   or md on p1-p8; live, `/` not the booted slot's squashfs, p7 not at
//!   /mnt/overlay or p8 not at `/var/lib/casaos_data`; grubenv unreadable;
//!   offline, anything of the disk mounted read-write, no slot GRUB would
//!   boot, or no os-release in its squashfs, or one whose `ID` isn't
//!   zimaos.  Offline, the raw partitions are marked (and hashed) only when
//!   nothing is refused.
//!
//! A disk is `ZimaOS`'s by the installer's fixed PARTUUIDs, never by a
//! casaos-* GPT name alone: a disk so named with PARTUUIDs of its own is
//! just another disk.

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::rawpart::{Pick, Use};
use crate::report::{BackupSource, MountHint};
use crate::snapcore::Env;
use crate::sys::{RUN_DIR, RoMountWords, Sys};

/// os-release's `ID`.
pub const OS_ID: &str = "zimaos";
/// The installer's GPT names, p1 to p8 (genimage-efi.cfg).
pub const NAMES: [&str; 8] = [
    "casaos-boot",
    "casaos-kernel0",
    "casaos-system0",
    "casaos-kernel1",
    "casaos-system1",
    "casaos-bootstate",
    "casaos-overlay",
    "casaos-data",
];
/// Their fixed partition GUIDs (PARTUUIDs), lower case: the same on every
/// install.
pub const GUIDS: [&str; 8] = [
    "b3dd0952-733c-4c88-8cba-cab9b8b4377f",
    "26700fc6-b0bc-4ccf-9837-ea1a4cba3e65",
    "8d3d53e3-6d49-4c38-8349-aff6859e82fd",
    "fc02a4f0-5350-406f-93a2-56cbed636b5f",
    "a3ec664e-32ce-4665-95ea-7ae90ce9aa20",
    "33236519-7f32-4dff-8002-3390b62c309d",
    "f1326040-5236-40eb-b683-aaa100a9afcf",
    "a52a4597-fa3a-4851-aefd-2fbe9f849079",
];
/// The Linux filesystem type (sgdisk's 8300).
pub const LINUX_FS: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// Their types: p1 an ESP (EF00), the rest 8300.
pub const TYPES: [&str; 8] = [
    crate::parttable::ESP,
    LINUX_FS,
    LINUX_FS,
    LINUX_FS,
    LINUX_FS,
    LINUX_FS,
    LINUX_FS,
    LINUX_FS,
];
/// boot.zimaos.partitions[].role, p1 to p8.
pub const ROLES: [&str; 8] = [
    "boot",
    "kernel0",
    "system0",
    "kernel1",
    "system1",
    "bootstate",
    "overlay",
    "data",
];
/// How many partitions, from p1, are raw: live (p7 is files there) and
/// offline (p7 raw too; docs/design/zimaos.md, decision 1).
pub const RAW_LIVE: usize = 6;
pub const RAW_OFFLINE: usize = 7;
/// boot.vfat's FAT serial and label: the same on every install.
pub const FAT_SERIAL: &str = "5A49-4D41";
pub const FAT_LABEL: &str = "casaos-boot";
/// On p1.
pub const GRUBENV: &str = "EFI/BOOT/grubenv";
pub const GRUB_CFG: &str = "EFI/BOOT/GRUB.CFG";
pub const FALLBACK: &str = "EFI/BOOT/BOOTX64.EFI";
/// The grubenv keys GRUB.CFG reads and saves.
pub const GRUBENV_KEYS: [&str; 6] = ["ORDER", "A_OK", "A_TRY", "B_OK", "B_TRY", "MACHINE_ID"];
/// Where `ZimaOS` mounts p1, p7 and p8, and p8's alias.
pub const BOOT_AT: &str = "/mnt/boot";
pub const OVERLAY_AT: &str = "/mnt/overlay";
pub const DATA_AT: &str = "/var/lib/casaos_data";
pub const DATA_ALIAS: &str = "/DATA";
/// On p7: the /etc overlay's upper and work directories, and
/// zimaos-etc-overlay's state.
pub const UPPER: &str = "upper_etc";
pub const WORK: &str = "work_etc";
pub const ETC_STATE: &str = ".etc-state";
/// The NVRAM entry legacy-installer's `register_uefi_boot_entry` makes.
pub const NVRAM_LABEL: &str = "ZimaOS";
pub const NVRAM_LOADER: &str = "\\EFI\\BOOT\\BOOTX64.EFI";
/// The directory of p8 that holds load's log (/DATA/.bko-holt on the
/// running system; decision 9), never on p7.
pub const LOG_DIR: &str = ".bko-holt";
/// The directory of p8 `ZimaOS` binds at /var/log, there from its first
/// boot: an offline restore's gate (`load::zimaos::MARKER_OFFLINE`).
pub const DATA_LOG: &str = ".log";
/// GRUB.CFG's tries before a slot is passed over.
const MAX_TRY: u32 = 3;

/// The codes of boot.zimaos's refusals (`refusal_codes`, beside `refusals`,
/// in the same order) and of its warnings (`warning_codes`).
pub mod code {
    /// The disk isn't the installer's eight (names, types, PARTUUIDs,
    /// numbers; nothing else on it; GPT; p1 FAT, p7 and p8 ext4).
    pub const LAYOUT: &str = "layout";
    /// The fixed PARTUUIDs on more than one disk.
    pub const DUPLICATE: &str = "duplicate";
    /// p1 mounted read-write.
    pub const BOOT_RW: &str = "boot_rw";
    /// p2-p6 mounted read-write (offline: any of the eight).
    pub const MOUNTED: &str = "mounted";
    /// Device-mapper or md on one of the eight.
    pub const HELD: &str = "held";
    /// Live: `/` isn't the booted slot's squashfs, or the command line's
    /// `rauc.slot=` and `root=PARTUUID=` disagree; offline: no slot GRUB
    /// would boot.
    pub const SLOT: &str = "slot";
    /// Live: p7 isn't at /mnt/overlay.
    pub const OVERLAY_NOT_MOUNTED: &str = "overlay_not_mounted";
    /// Live: p8 isn't at `/var/lib/casaos_data`.
    pub const DATA_NOT_MOUNTED: &str = "data_not_mounted";
    /// p1 or its grubenv can't be read.
    pub const GRUBENV: &str = "grubenv";
    /// Offline: the slot's squashfs has no os-release that could be read.
    pub const OS_RELEASE: &str = "os_release";

    /// Warnings.
    pub const OTHER_MOUNT: &str = "other_mount";
    /// Offline: a disk of the rescue system whose table couldn't be read
    /// for the fixed PARTUUIDs.
    pub const HOST_DISK_UNREAD: &str = "host_disk_unread";
    /// p8 couldn't be read for boot.zimaos.data (whether `.log` is there).
    pub const DATA_UNREAD: &str = "data_unread";
    pub const GRUB_CFG: &str = "grub_cfg";
    pub const MACHINE_ID: &str = "machine_id";
    pub const FAT_IDS: &str = "fat_ids";
    pub const OVERLAY_UNREAD: &str = "overlay_unread";
    pub const NO_FALLBACK: &str = "no_fallback";
}

// ---- parsers ------------------------------------------------------------

/// What the kernel command line says of the slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cmdline {
    /// `rauc.slot=` (A or B).
    pub rauc_slot: Option<String>,
    /// `root=PARTUUID=`, lower case.
    pub root_partuuid: Option<String>,
}

/// `/proc/cmdline`'s slot words; the last of each, as the kernel and RAUC
/// take them.
pub fn parse_cmdline(text: &str) -> Cmdline {
    let mut c = Cmdline::default();
    for w in text.split_whitespace() {
        if let Some(v) = w.strip_prefix("rauc.slot=") {
            c.rauc_slot = Some(v.to_string());
        } else if let Some(v) = w.strip_prefix("root=") {
            c.root_partuuid = v.strip_prefix("PARTUUID=").map(str::to_ascii_lowercase);
        }
    }
    c
}

/// The index (0 for p1) of slot SLOT's system partition: A p3, B p5.
pub fn system_index(slot: &str) -> Option<usize> {
    match slot {
        "A" => Some(2),
        "B" => Some(4),
        _ => None,
    }
}

/// GRUB's number of TEXT as GRUB.CFG's `[ ... -eq 1 ]` and `-lt 3` read
/// it (`grub_strtol`, base 0): leading blanks passed over, a `-`, then
/// `0x` hexadecimal, a leading `0` (before 0-7) octal, else decimal, up to
/// the first character that isn't a digit; 0 where there is none (GRUB says
/// "unrecognized number" and the test goes on with 0); clamped to `i64` as
/// GRUB clamps to `long`.
pub fn grub_number(text: &str) -> i64 {
    let mut t = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let neg = t.starts_with('-');
    if neg {
        t = &t[1..];
    }
    let b = t.as_bytes();
    let (base, digits) = match (b.first(), b.get(1)) {
        (Some(b'0'), Some(b'x')) => (16, &t[2..]),
        (Some(b'0'), Some(c)) if (b'0'..=b'7').contains(c) => (8, t),
        _ => (10, t),
    };
    let mut n: u64 = 0;
    for c in digits.chars() {
        let Some(d) = c.to_digit(base) else { break };
        n = n
            .saturating_mul(u64::from(base))
            .saturating_add(u64::from(d));
    }
    if neg {
        0i64.checked_sub_unsigned(n).unwrap_or(i64::MIN)
    } else {
        i64::try_from(n).unwrap_or(i64::MAX)
    }
}

/// The slot GRUB.CFG boots next with grubenv ENV, as 1.8.1's GRUB.CFG
/// selects it (`tests::GRUB_CFG_TEXT`, the installer's boot.vfat's): `set
/// ORDER="A B"`, the OKs and TRYs 0 and `MACHINE_ID` empty, then `load_env`
/// (so a key grubenv lacks has that value); `for SLOT in $ORDER`, the
/// first A or B whose OK `-eq 1` and TRY `-lt 3` (`grub_number`) boots
/// (another word sets no OK or TRY of its own, so it repeats the test the
/// word before it failed: passed over); else, `default` still 99, slot A's
/// rescue shell if `A_OK -eq 1`, then slot B's if `B_OK -eq 1` (B's wins,
/// the later `if`: rescue true); else none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NextBoot {
    pub slot: Option<String>,
    pub rescue: bool,
}

pub fn next_boot(env: &Env) -> NextBoot {
    let get = |k: &str| {
        env.get(k)
            .unwrap_or(if k == "ORDER" { "A B" } else { "0" })
            .to_string()
    };
    let num = |k: &str| grub_number(&get(k));
    for slot in get("ORDER").split_whitespace() {
        if !matches!(slot, "A" | "B") {
            continue;
        }
        if num(&format!("{slot}_OK")) == 1 && num(&format!("{slot}_TRY")) < i64::from(MAX_TRY) {
            return NextBoot {
                slot: Some(slot.to_string()),
                rescue: false,
            };
        }
    }
    let slot = if num("B_OK") == 1 {
        Some("B")
    } else if num("A_OK") == 1 {
        Some("A")
    } else {
        None
    };
    NextBoot {
        slot: slot.map(str::to_string),
        rescue: slot.is_some(),
    }
}

/// One `linux` line of GRUB.CFG that names a root by PARTUUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfgEntry {
    /// Its `rauc.slot=`.
    pub slot: Option<String>,
    /// Its `root=PARTUUID=`, lower case.
    pub partuuid: String,
    /// The GPT partition its kernel is read from (`(...,gptN)/bzImage`).
    pub kernel_part: Option<u32>,
    /// A rescue entry (`systemd.unit=recovery.target`).
    pub rescue: bool,
}

/// GRUB.CFG's entries (`CfgEntry`), in its order.
pub fn grub_cfg_entries(text: &str) -> Vec<CfgEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.first() != Some(&"linux") {
            continue;
        }
        let Some(partuuid) = words
            .iter()
            .rev()
            .find_map(|w| w.strip_prefix("root=PARTUUID="))
        else {
            continue;
        };
        let slot = words
            .iter()
            .rev()
            .find_map(|w| w.strip_prefix("rauc.slot="))
            .map(str::to_string);
        let kernel_part = words.get(1).and_then(|k| {
            let inner = k.split_once(')').map(|(a, _)| a)?;
            let n = inner.rsplit_once(",gpt").map(|(_, n)| n)?;
            n.parse::<u32>().ok()
        });
        out.push(CfgEntry {
            slot,
            partuuid: partuuid.to_ascii_lowercase(),
            kernel_part,
            rescue: words.contains(&"systemd.unit=recovery.target"),
        });
    }
    out
}

// ---- the layout -----------------------------------------------------------

fn s<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
    v.at(path).and_then(Value::as_str)
}

fn parts(d: &Value) -> impl Iterator<Item = &Value> {
    d.get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn name(v: &Value) -> String {
    s(v, &["name"]).unwrap_or("").to_string()
}

/// The node a disk or partition is read through.
fn node(v: &Value) -> String {
    s(v, &["path"]).map_or_else(|| format!("/dev/{}", name(v)), str::to_string)
}

fn fstype(p: &Value) -> &str {
    s(p, &["content", "type"]).unwrap_or("")
}

fn lower(p: &Value, k: &str) -> String {
    s(p, &[k]).unwrap_or("").to_ascii_lowercase()
}

/// The index (0 for p1) of the installer's partition P is, by GPT name,
/// type and fixed PARTUUID all three; None for any other.
pub fn role_of(p: &Value) -> Option<usize> {
    let (label, uuid, ty) = (
        s(p, &["partlabel"]).unwrap_or(""),
        lower(p, "uuid"),
        lower(p, "type"),
    );
    (0..8).find(|&i| label == NAMES[i] && uuid == GUIDS[i] && ty == TYPES[i])
}

/// Whether P is one of `ZimaOS`'s: it has one of the installer's fixed
/// PARTUUIDs (what init, GRUB.CFG and udev's by-partuuid go by).  A
/// casaos-* GPT name with a PARTUUID of its own is not: just another
/// disk's partition.
fn looks_zimaos(p: &Value) -> bool {
    GUIDS.contains(&lower(p, "uuid").as_str())
}

/// Whether disk D carries any of `ZimaOS`'s partitions (`looks_zimaos`).
pub fn may_be_zimaos_disk(d: &Value) -> bool {
    parts(d).any(looks_zimaos)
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

/// The `ZimaOS` disk and its eight partitions, p1 first.
#[derive(Debug, Clone)]
pub struct Found {
    pub disk: Value,
    pub parts: Vec<Value>,
}

/// The disk among DISKS laid out as the installer's eight, its faults said
/// in SAID; None when no disk carries any of `ZimaOS`'s partitions, or more
/// than one does (said).
pub fn find(disks: &[Value], said: &mut Said) -> Option<Found> {
    let ours: Vec<&Value> = disks.iter().filter(|d| may_be_zimaos_disk(d)).collect();
    let disk = match ours.as_slice() {
        [] => {
            said.refuse(code::LAYOUT, "ZimaOS: no disk here carries the installer's fixed PARTUUIDs: bko-holt reads ZimaOS's own layout (eight GPT partitions with fixed names, types and PARTUUIDs) only");
            return None;
        }
        [d] => (*d).clone(),
        more => {
            said.refuse(code::DUPLICATE, format!("ZimaOS: {} disks carry ZimaOS's partitions ({}): its init needs root=PARTUUID on exactly one disk, and a backup reads one; dump with the other taken out", more.len(), more.iter().map(|d| name(d)).collect::<Vec<_>>().join(", ")));
            return None;
        }
    };
    let dn = name(&disk);
    if s(&disk, &["partition_table", "type"]) != Some("gpt") {
        said.refuse(
            code::LAYOUT,
            format!(
                "ZimaOS: {dn}'s partition table is {}, not GPT",
                s(&disk, &["partition_table", "type"]).unwrap_or("unknown")
            ),
        );
    }
    let all: Vec<&Value> = parts(&disk).collect();
    let mut faults = Vec::new();
    let mut out = Vec::new();
    for i in 0..8 {
        let n = i as u64 + 1;
        match all
            .iter()
            .find(|p| p.get("number").and_then(Value::as_u64) == Some(n))
        {
            None => faults.push(format!("no partition {n} ({})", NAMES[i])),
            Some(p) => {
                if role_of(p) != Some(i) {
                    faults.push(format!(
                        "partition {n} ({}) is named \"{}\", of type {}, PARTUUID {}: the installer's is {}, {}, {}",
                        name(p),
                        s(p, &["partlabel"]).unwrap_or(""),
                        lower(p, "type"),
                        lower(p, "uuid"),
                        NAMES[i],
                        TYPES[i],
                        GUIDS[i]
                    ));
                }
                out.push((*p).clone());
            }
        }
    }
    let extra: Vec<String> = all
        .iter()
        .filter(|p| {
            !p.get("number")
                .and_then(Value::as_u64)
                .is_some_and(|n| (1..=8).contains(&n))
        })
        .map(|p| name(p))
        .collect();
    if !extra.is_empty() {
        faults.push(format!(
            "other partitions besides the eight ({}): they wouldn't be in the backup, and the restore makes the installer's eight only",
            extra.join(", ")
        ));
    }
    if !faults.is_empty() {
        said.refuse(
            code::LAYOUT,
            format!(
                "ZimaOS: {dn} isn't laid out as ZimaOS's installer lays it out: {}",
                faults.join("; ")
            ),
        );
    }
    if out.len() == 8 {
        for (i, want) in [(0, "vfat"), (6, "ext4"), (7, "ext4")] {
            let got = fstype(&out[i]);
            if got != want {
                said.refuse(
                    code::LAYOUT,
                    format!(
                        "ZimaOS: {} ({}) holds {}, not {want}",
                        name(&out[i]),
                        NAMES[i],
                        if got.is_empty() { "nothing known" } else { got }
                    ),
                );
            }
        }
    }
    (out.len() == 8).then_some(Found { disk, parts: out })
}

// ---- the raw partitions ---------------------------------------------------

/// Why partition I (0 for p1) is raw, in the dump's words.
fn raw_why(i: usize) -> String {
    let what = match i {
        0 => {
            "GRUB, GRUB.CFG and grubenv (its slot state and MACHINE_ID), and the FAT serial mnt-boot.mount and RAUC find it by"
        }
        1 | 3 => "a slot's kernel, a squashfs GRUB reads bzImage from",
        2 | 4 => "a slot's system, the squashfs `/` (GRUB.CFG and init find it by its PARTUUID)",
        5 => "RAUC's boot state",
        _ => {
            "the /etc overlay's upper and zimaos-etc-overlay's state, whose inode record a file restore would not keep (taken raw offline only)"
        }
    };
    format!(
        "ZimaOS's {} (p{}, fixed PARTUUID {}): {what}; its bytes, not its files",
        NAMES[i],
        i + 1,
        GUIDS[i]
    )
}

/// What `mark` makes of partition P in use as U: raw (an image, never an
/// empty slot) if it is one of the installer's first N (by `role_of`), not
/// mounted read-write and held by nothing.
pub fn decide(p: &Value, u: Use, n: usize) -> Option<Pick> {
    if u.rw || u.held {
        return None;
    }
    let i = role_of(p).filter(|&i| i < n)?;
    Some(Pick::Image(raw_why(i)))
}

/// Marks `ZimaOS`'s raw partitions of DISKS (`crate::rawpart::mark_with`):
/// p1-p6 live, p1-p7 OFFLINE; their backup sources.
pub fn mark(sys: &Sys, disks: &mut [Value], mounts: &[Mount], offline: bool) -> Vec<Value> {
    let n = if offline { RAW_OFFLINE } else { RAW_LIVE };
    crate::rawpart::mark_with(sys, disks, mounts, &|p, u| decide(p, u, n))
}

// ---- reading ----------------------------------------------------------------

/// Whether mount M is of partition P: by device number, or by the device
/// its source names.
fn mount_of(m: &Mount, p: &Value) -> bool {
    let devno = s(p, &["devno"]).filter(|d| !d.is_empty());
    devno == Some(m.devno.as_str())
        || (m.source.starts_with("/dev/")
            && (m.source == node(p)
                || p.get("links")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|l| l.as_str() == Some(m.source.as_str()))))
}

fn mounts_of<'a>(mounts: &'a [Mount], p: &Value) -> Vec<&'a Mount> {
    mounts.iter().filter(|m| mount_of(m, p)).collect()
}

fn is_rw(m: &Mount) -> bool {
    m.options.split(',').next() == Some("rw")
}

/// Whether P is mounted at AT itself (its file system's root there).
fn root_at(mounts: &[Mount], p: &Value, at: &str) -> bool {
    mounts_of(mounts, p)
        .iter()
        .any(|m| m.target == at && m.root == "/")
}

/// p1 read off the disk with `crate::fatfs`, not mounted: grubenv,
/// GRUB.CFG and the loader, the FAT serial and labels.
struct Boot {
    json: Value,
    env: Option<Env>,
    entries: Vec<CfgEntry>,
}

fn boot_read(sys: &Sys, disk: &Value, p: &Value) -> Boot {
    use crate::bytes::OffsetSource;
    let start = p.get("start_bytes").and_then(Value::as_u64).unwrap_or(0);
    let size = p.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
    let unread = |why: String| Boot {
        json: Obj::new().set("read", false).set("why", why).build(),
        env: None,
        entries: Vec::new(),
    };
    let Some(src) = sys.open_dev(&node(disk)) else {
        return unread(format!("{} can't be opened (not root?)", node(disk)));
    };
    let part = OffsetSource {
        inner: &src,
        start,
        len: size,
    };
    let vol = match crate::fatfs::Volume::open(&part) {
        Ok(v) => v,
        Err(e) => {
            return unread(format!(
                "{} isn't a FAT file system this reads: {e}",
                name(p)
            ));
        }
    };
    let file = |path: &str, max: u64| match vol.find(path) {
        Ok(Some(e)) if !e.dir => vol.read_file(&e, max).ok(),
        _ => None,
    };
    let env_bytes = file(GRUBENV, 64 << 10);
    let env = env_bytes.as_deref().map(crate::snapcore::parse_grubenv);
    let cfg = file(GRUB_CFG, 1 << 20);
    let entries = cfg
        .as_deref()
        .map(|b| grub_cfg_entries(&String::from_utf8_lossy(b)))
        .unwrap_or_default();
    let vars = env.as_ref().map(|e| {
        let mut o = Obj::new();
        for k in GRUBENV_KEYS {
            o.put(k, e.get(k).map(str::to_string));
        }
        o.build()
    });
    let next = env.as_ref().map(next_boot);
    let json = Obj::new()
        .set("read", true)
        .set("fat_serial", vol.serial_text())
        .set("fat_label", vol.dir_label())
        .set("fat_boot_label", vol.boot_label.clone())
        .set(
            "fallback",
            matches!(vol.find(FALLBACK), Ok(Some(e)) if !e.dir),
        )
        .set(
            "grubenv",
            Obj::new()
                .set("path", GRUBENV)
                .set("read", env.is_some())
                .set("vars", vars)
                // MACHINE_ID again under the key the redactor learns machine
                // ids by (redact/collect.rs), so a bug report's redaction
                // takes it out wherever it is (vars, the command line).
                .set(
                    "machine_id",
                    env.as_ref()
                        .and_then(|e| e.get("MACHINE_ID"))
                        .map(str::to_string),
                )
                .set(
                    "next_boot",
                    next.map(|n| {
                        Obj::new()
                            .set("slot", n.slot)
                            .set("rescue", n.rescue)
                            .build()
                    }),
                ),
        )
        .set(
            "grub_cfg",
            Obj::new()
                .set("path", GRUB_CFG)
                .set("read", cfg.is_some())
                .set("sha256", cfg.as_deref().map(crate::bytes::sha256_hex))
                .set(
                    "entries",
                    entries
                        .iter()
                        .map(|e| {
                            Obj::new()
                                .set("slot", e.slot.clone())
                                .set("partuuid", e.partuuid.as_str())
                                .set("kernel_part", e.kernel_part)
                                .set("rescue", e.rescue)
                                .build()
                        })
                        .collect::<Vec<_>>(),
                )
                .set("partuuids", {
                    let mut u: Vec<String> = entries.iter().map(|e| e.partuuid.clone()).collect();
                    u.sort();
                    u.dedup();
                    u
                }),
        )
        .build();
    Boot { json, env, entries }
}

/// p7's directories, read at BASE: whether `upper_etc`, `work_etc` and
/// `.etc-state` are there, and the upper's whiteouts (as Puppy counts
/// them).
fn overlay_json(sys: &Sys, base: &str, how: &str) -> Value {
    let at = |d: &str| format!("{}/{d}", base.trim_end_matches('/'));
    let count = crate::puppy::count_upper(&sys.p(&at(UPPER)));
    Obj::new()
        .set("read", true)
        .set("how", how)
        .set("upper_etc", sys.is_dir(&at(UPPER)))
        .set("work_etc", sys.is_dir(&at(WORK)))
        .set("etc_state", sys.is_dir(&at(ETC_STATE)))
        .set(
            "upper_count",
            count.map(|c| {
                Obj::new()
                    .set("entries", c.entries)
                    .set("whiteouts", c.whiteouts)
                    .set("other_devices", c.other_devices)
                    .build()
            }),
        )
        .build()
}

/// F(base) of partition P (ext4) offline, through a read-only mount of
/// dump's own at `RUN_DIR`/DIR (`crate::rolog`: a dirty journal replayed
/// into a throwaway snapshot, never into the partition); `{"read": false}`
/// when that can't be made, with a warning CODE saying TAIL.
fn ro_read(
    sys: &Sys,
    p: &Value,
    dir: &str,
    (code, tail): (&'static str, &str),
    said: &mut Said,
    f: impl FnOnce(&str) -> Value,
) -> Value {
    let dev = node(p);
    if !sys.privileged || !crate::sys::safe_name(&name(p), b"-_") {
        return Obj::new().set("read", false).build();
    }
    let own = format!("{RUN_DIR}/{dir}");
    let words = RoMountWords {
        cant_make: format!("ZimaOS: can't make {own} to read {dev}"),
        mount_failed: format!("ZimaOS: a read-only mount of {dev} at {own} failed, so {tail}"),
        still_mounted: format!(
            "ZimaOS: {dev} is still mounted read-only at {own}; `umount {own}` when this dump is done"
        ),
    };
    match crate::rolog::with_ro_mount(sys, "ext4", &dev, &name(p), &own, &words, f) {
        Ok(Some(v)) => v,
        Ok(None) => Obj::new().set("read", false).build(),
        Err(e) => {
            said.warn(
                sys,
                code,
                format!("ZimaOS: {} isn't read: {e}, so {tail}", name(p)),
            );
            Obj::new().set("read", false).build()
        }
    }
}

/// p7's directories offline (`ro_read`).
fn overlay_offline(sys: &Sys, p: &Value, said: &mut Said) -> Value {
    ro_read(
        sys,
        p,
        "zimaos-overlay",
        (
            code::OVERLAY_UNREAD,
            "boot.zimaos.overlay doesn't say what p7 holds; it is backed up raw all the same",
        ),
        said,
        |b| overlay_json(sys, b, "read-only mount"),
    )
}

/// What load's boot gate on an offline dump needs to know of p8 at BASE:
/// whether its `.log` (ZimaOS's /var/log, made on its first boot) is there
/// (`load::zimaos::MARKER_OFFLINE`), as GNOME OS records
/// `restored_marker_present`.
fn data_json(sys: &Sys, base: &str, how: &str) -> Value {
    Obj::new()
        .set("read", true)
        .set("how", how)
        .set(
            "log",
            sys.exists(&format!("{}/{DATA_LOG}", base.trim_end_matches('/'))),
        )
        .build()
}

/// p8's `data_json` offline (`ro_read`).
fn data_offline(sys: &Sys, p: &Value, said: &mut Said) -> Value {
    let v = ro_read(
        sys,
        p,
        "zimaos-data",
        (
            code::DATA_UNREAD,
            "whether p8 has .log (the restore's boot gate) isn't known",
        ),
        said,
        |b| data_json(sys, b, "read-only mount"),
    );
    if v.get("read") != Some(&Value::Bool(true))
        && sys.privileged
        && !said.warnings.iter().any(|(c, _)| *c == code::DATA_UNREAD)
    {
        said.warn(sys, code::DATA_UNREAD, format!("ZimaOS: {} (casaos-data) couldn't be read, so whether it has {DATA_LOG} (the restore's boot gate) isn't known; load refuses such a dump", name(p)));
    }
    v
}

/// One partition in boot.zimaos.partitions.
fn part_json(i: usize, p: &Value, mounts: &[Mount], at: Option<&str>) -> Value {
    let g = |k: &str| p.get(k).cloned().unwrap_or(Value::Null);
    let mut ms: Vec<&Mount> = mounts_of(mounts, p);
    ms.sort_by(|a, b| a.target.cmp(&b.target));
    Obj::new()
        .set("number", i as u64 + 1)
        .set("role", ROLES[i])
        .set("device", name(p))
        .set("partlabel", g("partlabel"))
        .set("partuuid", g("uuid"))
        .set("type", g("type"))
        .set("start_bytes", g("start_bytes"))
        .set("size_bytes", g("size_bytes"))
        .set("fstype", s(p, &["content", "type"]))
        .set("fs_uuid", s(p, &["content", "uuid"]))
        .set("fs_label", s(p, &["content", "label"]))
        .set("raw", p.get("raw_partition").is_some_and(|r| !r.is_null()))
        .set("at", at)
        .set(
            "mounts",
            ms.iter()
                .map(|m| {
                    Obj::new()
                        .set("at", m.target.as_str())
                        .set("root", m.root.as_str())
                        .set("rw", is_rw(m))
                        .build()
                })
                .collect::<Vec<_>>(),
        )
        .build()
}

const OVERLAY_NOTE: &str = "ZimaOS: casaos-overlay (p7), where ZimaOS has it at /mnt/overlay: upper_etc is the /etc overlay's upper (its 0:0 character-device whiteouts and trusted.overlay.* xattrs kept as they are; read as root), work_etc load restores empty, .etc-state is zimaos-etc-overlay's generations; var/lib/rauc and var/lib/zerotier-one, bound elsewhere, are read here. Read here, never through the merged /etc";
const DATA_NOTE: &str = "ZimaOS: casaos-data (p8), where ZimaOS has it at /var/lib/casaos_data; /DATA is the same file system, and /var/log, /var/lib/docker, /opt, /media and the rest are binds of its hidden directories: all read once, here";
const DATA_NOTE_OFFLINE: &str = "ZimaOS: casaos-data (p8), which ZimaOS mounts at /var/lib/casaos_data (and /DATA, and binds of its hidden directories at /var/log, /var/lib/docker, /opt, /media...): mounted read-only here for the backup (`bko-holt ro-mount`) and unmounted after";

fn source(p: &Value, at: &str, from: Option<&str>, note: &str) -> BackupSource {
    let ty = fstype(p).to_string();
    BackupSource {
        path: at.to_string(),
        from: from.map(str::to_string),
        mount: from.is_none().then(|| MountHint {
            device: node(p),
            fstype: ty.clone(),
            options: crate::rolog::clean_options(&ty).to_string(),
            command: crate::rolog::hint_command(&ty, &node(p), at),
        }),
        device: Some(name(p)),
        fstype: ty,
        source: node(p),
        subvol: None,
        note: Some(note.to_string()),
    }
}

/// boot.zimaos and what goes with it in the rest of the dump.
pub struct Dump {
    pub json: Value,
    /// `storage.backup_sources`' file systems: p7 (live) and p8, in place
    /// of the mounts'.
    pub sources: Vec<BackupSource>,
    /// Offline: the raw partitions' sources (`mark`'s); live, the report
    /// has them.
    pub raw_sources: Vec<Value>,
    /// The tree's devices (kernel names).
    pub devices: Vec<String>,
    /// p1's kernel name: offline, its ESP image is not kept (it is raw).
    pub boot_device: Option<String>,
    /// Offline: os-release out of the slot's squashfs.
    pub os: Option<OsRelease>,
    pub refusals: Vec<String>,
}

fn finish(o: Obj, said: &Said) -> (Value, Vec<String>) {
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
    (json, refusals)
}

fn refused(live: bool, said: &Said) -> Dump {
    let (json, refusals) = finish(Obj::new().set("live", live), said);
    Dump {
        json,
        sources: Vec::new(),
        raw_sources: Vec::new(),
        devices: Vec::new(),
        boot_device: None,
        os: None,
        refusals,
    }
}

/// The checks both kinds of dump make of p1 (`boot_read`'s) and of what
/// GRUB.CFG names.
fn check_boot(sys: &Sys, b: &Boot, said: &mut Said) {
    if b.json.get("read") != Some(&Value::Bool(true)) {
        said.refuse(code::GRUBENV, format!("ZimaOS: p1 (casaos-boot) can't be read ({}), so its grubenv (the slots' state, MACHINE_ID) isn't known", s(&b.json, &["why"]).unwrap_or("")));
        return;
    }
    if b.env.is_none() {
        said.refuse(code::GRUBENV, format!("ZimaOS: p1 (casaos-boot) has no {GRUBENV} that could be read: the slots' state and MACHINE_ID aren't known"));
    }
    if b.env
        .as_ref()
        .is_some_and(|e| e.get("MACHINE_ID").is_none_or(|v| v.trim().is_empty()))
    {
        said.warn(sys, code::MACHINE_ID, "ZimaOS: grubenv's MACHINE_ID is empty: the next boot is a first boot (casaos-first-boot.service sets the host name again), restored or not");
    }
    let (serial, label) = (s(&b.json, &["fat_serial"]), s(&b.json, &["fat_label"]));
    if serial != Some(FAT_SERIAL) || label.or(s(&b.json, &["fat_boot_label"])) != Some(FAT_LABEL) {
        said.warn(sys, code::FAT_IDS, format!("ZimaOS: p1's FAT serial is {} and its label {}, not the installer's {FAT_SERIAL} and {FAT_LABEL} (mnt-boot.mount finds p1 by its label); restored byte for byte as it is", serial.unwrap_or("unknown"), label.unwrap_or("none")));
    }
    if b.json.get("fallback") != Some(&Value::Bool(true)) {
        said.warn(
            sys,
            code::NO_FALLBACK,
            format!("ZimaOS: p1 has no {FALLBACK}, the loader ZimaOS's NVRAM entry boots"),
        );
    }
    for (slot, i) in [("A", 2), ("B", 4)] {
        let named: Vec<&CfgEntry> = b
            .entries
            .iter()
            .filter(|e| e.slot.as_deref() == Some(slot))
            .collect();
        if named.is_empty() || named.iter().any(|e| e.partuuid != GUIDS[i]) {
            said.warn(sys, code::GRUB_CFG, format!("ZimaOS: {GRUB_CFG} doesn't boot slot {slot} from {} ({}) as the installer's does: it names {}", NAMES[i], GUIDS[i], if named.is_empty() { "no such entry".to_string() } else { named.iter().map(|e| e.partuuid.as_str()).collect::<Vec<_>>().join(", ") }));
        }
    }
}

/// The checks both kinds make of how the eight are in use: none held by
/// device-mapper or md, none (live: p1 by its own words, p2-p6) mounted
/// read-write.
fn check_use(f: &Found, mounts: &[Mount], live: bool, said: &mut Said) {
    for (i, p) in f.parts.iter().enumerate() {
        let holders: Vec<&str> = p
            .get("holders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !holders.is_empty() {
            said.refuse(code::HELD, format!("ZimaOS: {} ({}) is held by {}: ZimaOS's installer puts nothing between its partitions and their file systems", name(p), NAMES[i], holders.join(", ")));
        }
        let rw: Vec<String> = mounts_of(mounts, p)
            .iter()
            .filter(|m| is_rw(m))
            .map(|m| m.target.clone())
            .collect();
        if rw.is_empty() {
            continue;
        }
        if !live {
            said.refuse(code::MOUNTED, format!("ZimaOS: {} ({}) is mounted read-write here at {}: unmount it before dump --disk, which reads the disk as it lies", name(p), NAMES[i], rw.join(", ")));
        } else if i == 0 {
            said.refuse(code::BOOT_RW, format!("ZimaOS: p1 ({}, {}) is mounted read-write at {}, and GRUB's slot state and MACHINE_ID on it are backed up raw: remount {BOOT_AT} read-only, or dump offline", name(p), NAMES[0], rw.join(", ")));
        } else if i < RAW_LIVE {
            said.refuse(code::MOUNTED, format!("ZimaOS: {} ({}) is mounted read-write at {}: its bytes are backed up raw, so nothing may write it while they're read", name(p), NAMES[i], rw.join(", ")));
        }
    }
}

/// The live input from the report.
pub struct LiveInput<'a> {
    pub os_id: Option<&'a str>,
    /// `storage.disks`, the raw partitions marked (`mark`).
    pub disks: &'a [Value],
    pub mounts: &'a [Mount],
    /// The generic `backup_sources`, for the warning about what isn't in the tree.
    pub sources: &'a [BackupSource],
}

/// boot.zimaos of a running `ZimaOS` (os-release's ID), None for any other
/// system.
#[allow(clippy::too_many_lines, clippy::many_single_char_names)]
pub fn live(sys: &Sys, i: &LiveInput<'_>) -> Option<Dump> {
    if i.os_id != Some(OS_ID) {
        return None;
    }
    let mut said = Said::default();
    let Some(f) = find(i.disks, &mut said) else {
        return Some(refused(true, &said));
    };
    check_use(&f, i.mounts, true, &mut said);
    // The slot: `/` the booted slot's squashfs, as the command line says.
    let cmd = sys
        .read("/proc/cmdline")
        .map(|t| parse_cmdline(&t))
        .unwrap_or_default();
    let root = i.mounts.iter().rev().find(|m| m.target == "/");
    let root_part = root.and_then(|m| (0..8).find(|&k| mount_of(m, &f.parts[k])));
    let slot = cmd.rauc_slot.clone();
    let want = slot.as_deref().and_then(system_index);
    match (want, root_part, root) {
        (None, ..) => said.refuse(
            code::SLOT,
            format!(
                "ZimaOS: the kernel command line has {}: not booted by ZimaOS's GRUB.CFG",
                cmd.rauc_slot.as_deref().map_or_else(
                    || "no rauc.slot=".to_string(),
                    |x| format!("rauc.slot={x}, not A or B")
                )
            ),
        ),
        (Some(w), r, m) if r != Some(w) || m.is_some_and(|m| m.fstype != "squashfs") => said
            .refuse(
                code::SLOT,
                format!(
                    "ZimaOS: `/` is {}, not slot {}'s squashfs on {} ({})",
                    m.map_or_else(
                        || "not mounted".to_string(),
                        |m| format!("{} ({})", m.source, m.fstype)
                    ),
                    slot.as_deref().unwrap_or(""),
                    name(&f.parts[w]),
                    NAMES[w]
                ),
            ),
        (Some(w), ..) if cmd.root_partuuid.as_deref() != Some(GUIDS[w]) => said.refuse(
            code::SLOT,
            format!(
                "ZimaOS: the kernel command line's root=PARTUUID={} isn't slot {}'s {} ({})",
                cmd.root_partuuid.as_deref().unwrap_or(""),
                slot.as_deref().unwrap_or(""),
                NAMES[w],
                GUIDS[w]
            ),
        ),
        _ => {}
    }
    let overlay_there = root_at(i.mounts, &f.parts[6], OVERLAY_AT);
    if !overlay_there {
        said.refuse(code::OVERLAY_NOT_MOUNTED, format!("ZimaOS: p7 ({}, {}) isn't mounted at {OVERLAY_AT}, where ZimaOS's init mounts it: not a running ZimaOS as this module knows it", name(&f.parts[6]), NAMES[6]));
    }
    let data_there = root_at(i.mounts, &f.parts[7], DATA_AT);
    if !data_there {
        said.refuse(code::DATA_NOT_MOUNTED, format!("ZimaOS: p8 ({}, {}) isn't mounted at {DATA_AT}, where ZimaOS mounts it: not a running ZimaOS as this module knows it", name(&f.parts[7]), NAMES[7]));
    }
    let boot = boot_read(sys, &f.disk, &f.parts[0]);
    check_boot(sys, &boot, &mut said);
    let overlay = if overlay_there {
        overlay_json(sys, OVERLAY_AT, "where ZimaOS has it")
    } else {
        Obj::new().set("read", false).build()
    };
    let data = if data_there {
        data_json(sys, DATA_AT, "where ZimaOS has it")
    } else {
        Obj::new().set("read", false).build()
    };
    let sources = vec![
        source(
            &f.parts[6],
            OVERLAY_AT,
            overlay_there.then_some(OVERLAY_AT),
            OVERLAY_NOTE,
        ),
        source(&f.parts[7], DATA_AT, Some(DATA_AT), DATA_NOTE),
    ];
    let devices: Vec<String> = sources.iter().filter_map(|x| x.device.clone()).collect();
    // Every other file system mounted: not in the tree, said now.
    for x in i
        .sources
        .iter()
        .filter(|x| x.device.as_ref().is_none_or(|d| !devices.contains(d)))
    {
        said.warn(sys, code::OTHER_MOUNT, format!("ZimaOS: {} ({}) is not in the backup tree, which is p7 at {OVERLAY_AT}, p8 at {DATA_AT} and the raw partitions only (docs/design/zimaos.md); its files are not backed up", x.path, x.device.as_deref().unwrap_or(&x.source)));
    }
    let partitions: Vec<Value> = (0..8)
        .map(|k| {
            let at = match k {
                6 => Some(OVERLAY_AT),
                7 => Some(DATA_AT),
                _ => None,
            };
            part_json(k, &f.parts[k], i.mounts, at)
        })
        .collect();
    let o = Obj::new()
        .set("live", true)
        .set("disk", name(&f.disk))
        .set("slot", slot)
        .set(
            "cmdline",
            Obj::new()
                .set("rauc_slot", cmd.rauc_slot.clone())
                .set("root_partuuid", cmd.root_partuuid.clone()),
        )
        .set("partitions", partitions)
        .set("boot", boot.json)
        .set("overlay", overlay)
        .set("data", data)
        .set("data_alias", DATA_ALIAS)
        .set("log_dir", LOG_DIR)
        .set("nvram", nvram_json());
    let (json, refusals) = finish(o, &said);
    Some(Dump {
        json,
        sources,
        raw_sources: Vec::new(),
        devices,
        boot_device: Some(name(&f.parts[0])),
        os: None,
        refusals,
    })
}

fn nvram_json() -> Value {
    Obj::new()
        .set("label", NVRAM_LABEL)
        .set("loader", NVRAM_LOADER)
        .build()
}

/// os-release out of slot SLOT's squashfs on partition P (`unsquashfs
/// -cat`, as Tiny Hat's): usr/lib/os-release, else etc/os-release (where
/// that is a link, unsquashfs prints nothing usable).
fn squashfs_os(sys: &Sys, p: &Value) -> Option<(String, OsRelease)> {
    let dev = node(p);
    ["usr/lib/os-release", "etc/os-release"]
        .iter()
        .find_map(|f| {
            sys.run("unsquashfs", &["-cat", &dev, f])
                .filter(|t| t.contains("ID="))
                .map(|t| (format!("{dev} {f}"), crate::osrel::parse(&t)))
        })
}

/// Each whole disk of this machine (`/sys/block`) whose GPT could be read,
/// with its partitions' PARTUUIDs (lower case); and those that couldn't be
/// opened or read, though they have a size.  `offline` looks for the fixed
/// PARTUUIDs on all of them, not only on the disks `dump --disk` was given.
pub fn host_disks(sys: &Sys) -> (Vec<(String, Vec<String>)>, Vec<String>) {
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    if !sys.privileged {
        return (out, unread);
    }
    for n in sys.list("/sys/block") {
        if !crate::sys::safe_dev_name(&n) {
            continue;
        }
        let size = sys
            .read_trim(&format!("/sys/block/{n}/size"))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        if size == 0 {
            continue; // an empty drive or loop device: no table
        }
        let ss = sys
            .read_trim(&format!("/sys/block/{n}/queue/logical_block_size"))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(512)
            .max(512);
        // Not sys.open_dev, which warns of each node it can't open: one
        // warning of ours says what that means here.
        let Ok(src) = crate::bytes::FileSource::open(&sys.p(&format!("/dev/{n}"))) else {
            unread.push(n);
            continue;
        };
        if let Some(gpt) = crate::parttable::read_gpt(&src, ss) {
            out.push((
                n,
                gpt.parts
                    .iter()
                    .map(|p| p.uuid.to_ascii_lowercase())
                    .collect(),
            ));
        }
    }
    (out, unread)
}

/// The kernel name of the disk node PATH (`/dev/disk/by-id/...` too, as
/// the system has it: the link followed).
fn kernel_name(sys: &Sys, path: &str) -> String {
    std::fs::canonicalize(sys.p(path))
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| path.trim_start_matches("/dev/").to_string())
}

/// boot.zimaos of the disks DISKS read offline (`dump --disk`), None when
/// none carries `ZimaOS`'s fixed PARTUUIDs.  Its raw partitions (p1-p7) are
/// marked in DISKS once nothing is refused.  Every other disk of this
/// machine is looked at for the fixed PARTUUIDs too (`host_disks`).
pub fn offline(sys: &Sys, disks: &mut [Value]) -> Option<Dump> {
    if !disks.iter().any(may_be_zimaos_disk) {
        return None;
    }
    offline_with(sys, disks, &host_disks(sys))
}

/// `offline`, the machine's disks HOST given (`host_disks`'s).
#[allow(clippy::too_many_lines)]
pub fn offline_with(
    sys: &Sys,
    disks: &mut [Value],
    (host, unread): &(Vec<(String, Vec<String>)>, Vec<String>),
) -> Option<Dump> {
    if !disks.iter().any(may_be_zimaos_disk) {
        return None;
    }
    let mounts: Vec<Mount> = sys
        .read("/proc/self/mountinfo")
        .map(|t| crate::mounts::parse_mountinfo(&t))
        .unwrap_or_default();
    let mut said = Said::default();
    let Some(f) = find(disks, &mut said) else {
        return Some(refused(false, &said));
    };
    check_use(&f, &mounts, false, &mut said);
    // The fixed PARTUUIDs on a disk of this machine not given to dump
    // --disk: udev's by-partuuid, and the restored system's init, may take
    // that one.
    let given: Vec<String> = disks
        .iter()
        .flat_map(|d| [name(d), kernel_name(sys, &node(d))])
        .collect();
    for (d, uuids) in host.iter().filter(|(d, _)| !given.contains(d)) {
        let hits: Vec<&str> = uuids
            .iter()
            .map(String::as_str)
            .filter(|u| GUIDS.contains(u))
            .collect();
        if !hits.is_empty() {
            said.refuse(code::DUPLICATE, format!("ZimaOS: /dev/{d}, a disk of this machine not given to dump --disk, carries ZimaOS's fixed PARTUUIDs too ({}): /dev/disk/by-partuuid and ZimaOS's init may take that disk's partitions for {}'s; detach it (or erase it) and dump again", hits.join(", "), name(&f.disk)));
        }
    }
    for d in unread.iter().filter(|d| !given.contains(d)) {
        said.warn(sys, code::HOST_DISK_UNREAD, format!("ZimaOS: /dev/{d} couldn't be read, so whether it carries ZimaOS's fixed PARTUUIDs too isn't known: detach it before the restored system's first boot if it does"));
    }
    let boot = boot_read(sys, &f.disk, &f.parts[0]);
    check_boot(sys, &boot, &mut said);
    let next = boot.env.as_ref().map(next_boot).unwrap_or_default();
    if boot.env.is_some() && next.slot.is_none() {
        said.refuse(
            code::SLOT,
            "ZimaOS: grubenv has no slot GRUB.CFG would boot (neither A_OK nor B_OK is 1)",
        );
    }
    let os = next
        .slot
        .as_deref()
        .and_then(system_index)
        .and_then(|k| squashfs_os(sys, &f.parts[k]));
    match &os {
        None if next.slot.is_some() => said.refuse(code::OS_RELEASE, format!("ZimaOS: slot {}'s squashfs has no os-release that could be read (`unsquashfs -cat` of usr/lib/os-release and etc/os-release: is squashfs-tools installed?), so which release this is isn't known", next.slot.as_deref().unwrap_or(""))),
        Some((from, o)) if o.get("ID") != Some(OS_ID) => said.refuse(code::OS_RELEASE, format!("ZimaOS: slot {}'s os-release ({from}) says ID={}, not {OS_ID}: not ZimaOS as bko-holt knows it, though its disk is laid out as ZimaOS's installer lays it out", next.slot.as_deref().unwrap_or(""), o.get("ID").unwrap_or(""))),
        _ => {}
    }
    let overlay = overlay_offline(sys, &f.parts[6], &mut said);
    let data = data_offline(sys, &f.parts[7], &mut said);
    // The raw partitions, read (and hashed) only now that nothing refuses.
    let (raw_sources, f) = if said.refusals.is_empty() {
        let r = mark(sys, disks, &mounts, true);
        let f = find(disks, &mut Said::default()).unwrap_or(f);
        (r, f)
    } else {
        (Vec::new(), f)
    };
    let sources = vec![source(&f.parts[7], DATA_AT, None, DATA_NOTE_OFFLINE)];
    let devices = vec![name(&f.parts[7])];
    let partitions: Vec<Value> = (0..8)
        .map(|k| part_json(k, &f.parts[k], &mounts, (k == 7).then_some(DATA_AT)))
        .collect();
    let o = Obj::new()
        .set("live", false)
        .set("disk", name(&f.disk))
        .set("slot", next.slot.clone())
        .set("cmdline", Value::Null)
        .set("os_release_from", os.as_ref().map(|(src, _)| src.as_str()))
        .set("partitions", partitions)
        .set("boot", boot.json)
        .set("overlay", overlay)
        .set("data", data)
        .set("data_alias", DATA_ALIAS)
        .set("log_dir", LOG_DIR)
        .set("nvram", nvram_json());
    let (json, refusals) = finish(o, &said);
    Some(Dump {
        json,
        sources,
        raw_sources,
        devices,
        boot_device: Some(name(&f.parts[0])),
        os: os.map(|(_, o)| o),
        refusals,
    })
}

/// BOOT (the dump's boot section) with boot.zimaos in it.
pub fn add_to_boot(mut boot: Value, d: Option<&Dump>) -> Value {
    if let Some(d) = d {
        boot.put("zimaos", d.json.clone());
    }
    boot
}

/// Why a dump can't be used, when it's `ZimaOS`'s and refused.
pub fn refusal(v: &Value) -> Option<String> {
    let r: Vec<&str> = v
        .at(&["boot", "zimaos", "refusals"])
        .and_then(Value::as_array)?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    (!r.is_empty()).then(|| r.join("; "))
}

/// The report of a `ZimaOS` disk read offline (`dump --disk`): os-release
/// out of the slot's squashfs, p8 as the backup's file source (with the
/// read-only mount a backup makes for it) beside p1-p7's raw images,
/// boot.zimaos.  No fstab: `ZimaOS` mounts its partitions itself.  The
/// firmware is UEFI where p1 has `EFI/BOOT/BOOTX64.EFI` (BIOS where there is
/// MBR boot code too, as `crate::other::offline::report` tells it).
pub fn report(
    sys: &Sys,
    d: &Dump,
    disks_json: Vec<Value>,
    (bios, uefi): (bool, bool),
    evidence: Vec<String>,
    generated: &str,
) -> Value {
    let g = |k: &str| d.os.as_ref().and_then(|o| o.get(k)).map(str::to_string);
    let os = Obj::new()
        .set("id", g("ID"))
        .set("version_id", g("VERSION_ID"))
        .set("pretty_name", g("PRETTY_NAME"))
        .set("read_offline", true)
        .set("architecture", "x86_64")
        .set("machine", "x86_64");
    let mode = if uefi && !bios { "uefi" } else { "bios" };
    let boots: Vec<&str> = [(bios, "bios"), (uefi, "uefi")]
        .into_iter()
        .filter(|(b, _)| *b)
        .map(|(_, m)| m)
        .collect();
    let mut sources: Vec<Value> = d.sources.iter().map(BackupSource::to_json).collect();
    sources.extend(d.raw_sources.iter().cloned());
    sources.sort_by(|a, b| {
        a.get("path")
            .and_then(Value::as_str)
            .cmp(&b.get("path").and_then(Value::as_str))
    });
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", Vec::<Value>::new())
        .set("backup_sources", sources)
        .set("swaps", Vec::<Value>::new())
        .set("fstab", Vec::<Value>::new());
    let boot = Obj::new()
        .set(
            "loader",
            Obj::new()
                .set("name", "grub")
                .set("firmware", mode)
                .set("evidence", evidence),
        )
        .build();
    let boot = add_to_boot(boot, Some(d));
    let mut out = Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", crate::report::SCHEMA)
        .set(
            "tool",
            Obj::new()
                .set("name", "bko-holt")
                .set("version", env!("CARGO_PKG_VERSION")),
        )
        .set("generated", generated)
        .set("privileged", sys.privileged)
        .set("host", Obj::new().set("hostname", Value::Null))
        .set("os", os)
        .set("firmware", Obj::new().set("mode", mode).set("boots", boots))
        .set("storage", storage)
        .set("boot", boot);
    out.put("warnings", sys.warnings());
    out.build()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `ZimaOS` 1.8.1's GRUB.CFG, whole and byte for byte: EFI/BOOT/GRUB.CFG
    /// of the installer image's data/boot.vfat.gz
    /// (zimaos-x86_64-1.8.1_installer.img, partition 2), SHA-256
    /// `GRUB_CFG_SHA256`.  `next_boot` follows its selection loop.
    pub(crate) const GRUB_CFG_TEXT: &str = r##"set default=99
set timeout=1

set ORDER="A B"
set A_OK=0
set B_OK=0
set A_TRY=0
set B_TRY=0
set MACHINE_ID=""
load_env

# select bootable slot
for SLOT in $ORDER; do
    if [ "$SLOT" == "A" ]; then
        INDEX=0
        OK=$A_OK
        TRY=$A_TRY
    fi
    if [ "$SLOT" == "B" ]; then
        INDEX=1
        OK=$B_OK
        TRY=$B_TRY
    fi
    if [ "$OK" -eq 1 -a "$TRY" -lt 3 ]; then
        default=$INDEX

        # increment attempts and save back to slot
        if [ "$TRY" -eq 1 ]; then
            TRY=2
        elif [ "$TRY" -eq 2 ]; then
            TRY=3
	else
            TRY=1
        fi

	if [ "$SLOT" == "A" ]; then
            A_TRY=$TRY
        fi
	if [ "$SLOT" == "B" ]; then
            B_TRY=$TRY
        fi

        break
    fi
done

# No bootable slot found, choose rescue...
if [ "$default" -eq 99 ]; then
    if [ "$A_OK" -eq 1 ]; then
        default=2
    fi
    if [ "$B_OK" -eq 1 ]; then
        default=3
    fi
fi

if [ "$MACHINE_ID" == "" ]; then
    boot_condition="systemd.condition-first-boot=true"
fi

save_env A_TRY A_OK B_TRY B_OK ORDER MACHINE_ID

default_cmdline="rootwait net.naming-scheme=v250 systemd.machine_id=$MACHINE_ID fsck.repair=yes $boot_condition"
# cmdline.txt belongs to the OS. Keep user additions in a separate file on
# the shared boot partition so the same parameters apply to both slots.
file_env -f ($root)/cmdline.txt cmdline
user_cmdline=""
if [ -f ($root)/cmdline.user.txt ]; then
    file_env -f ($root)/cmdline.user.txt user_cmdline
fi

# root is a full HDD/partition definition in GRUB format like hd0,gpt1
# We extract the part before the comma to then append our own partition index
# at the end. This is hacky but the best way I found
regexp --set 1:boothd (.+),.+ ${root}

menuentry "Slot A (OK=$A_OK TRY=$A_TRY)" {
    linux (${boothd},gpt2)/bzImage $default_cmdline $cmdline $user_cmdline root=PARTUUID=8d3d53e3-6d49-4c38-8349-aff6859e82fd rauc.slot=A
}

menuentry "Slot B (OK=$B_OK TRY=$B_TRY)" {
    linux (${boothd},gpt4)/bzImage $default_cmdline $cmdline $user_cmdline root=PARTUUID=a3ec664e-32ce-4665-95ea-7ae90ce9aa20 rauc.slot=B
}

menuentry "Slot A (rescue shell)" {
    linux (${boothd},gpt2)/bzImage $default_cmdline $cmdline $user_cmdline root=PARTUUID=8d3d53e3-6d49-4c38-8349-aff6859e82fd init=/usr/lib/systemd/systemd rauc.slot=A systemd.unit=recovery.target
}

menuentry "Slot B (rescue shell)" {
    linux (${boothd},gpt4)/bzImage $default_cmdline $cmdline $user_cmdline root=PARTUUID=a3ec664e-32ce-4665-95ea-7ae90ce9aa20 init=/usr/lib/systemd/systemd rauc.slot=B systemd.unit=recovery.target
}
"##;
    pub(crate) const GRUB_CFG_SHA256: &str =
        "4b38b1045db7f7a4ca975b3ba49671383a5775a92faa9f4da27f526980885a4b";

    /// A grubenv block (1024 bytes, `#` padded) with these lines.
    pub(crate) fn grubenv(lines: &str) -> Vec<u8> {
        let mut b = format!("# GRUB Environment Block\n{lines}").into_bytes();
        b.resize(1024, b'#');
        b
    }

    /// The rehearsal's grubenv after mark-good (boot 3).
    pub(crate) const MACHINE_ID: &str = "bba2f7eac7d44fc59962abe7628d76f5";
    pub(crate) fn good_env() -> String {
        format!("ORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\nMACHINE_ID={MACHINE_ID}\n")
    }

    #[test]
    fn reads_grubenv_and_next_boot() {
        let e = crate::snapcore::parse_grubenv(&grubenv(&good_env()));
        assert_eq!(e.get("ORDER"), Some("A B"));
        assert_eq!(e.get("MACHINE_ID"), Some(MACHINE_ID));
        assert_eq!(e.get("B_OK"), Some("0"));
        let nb = |t: &str| next_boot(&crate::snapcore::parse_grubenv(&grubenv(t)));
        let want = |s: Option<&str>, rescue: bool| NextBoot {
            slot: s.map(str::to_string),
            rescue,
        };
        assert_eq!(nb(&good_env()), want(Some("A"), false));
        // The installer's own: A_OK=1, nothing tried yet, no MACHINE_ID.
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=0\nB_OK=0\nB_TRY=0\n"),
            want(Some("A"), false)
        );
        // A tried twice still boots; three times, A's rescue shell.
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=2\nB_OK=0\nB_TRY=0\n"),
            want(Some("A"), false)
        );
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=3\nB_OK=0\nB_TRY=0\n"),
            want(Some("A"), true)
        );
        // After an update to B.
        assert_eq!(
            nb("ORDER=B A\nA_OK=1\nA_TRY=0\nB_OK=1\nB_TRY=1\n"),
            want(Some("B"), false)
        );
        // Both used up: B's rescue wins, as GRUB.CFG's later `if` does.
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=3\nB_OK=1\nB_TRY=3\n"),
            want(Some("B"), true)
        );
        assert_eq!(nb("ORDER=A B\nA_OK=0\nB_OK=0\n"), want(None, false));
        // Only A good but used up: A's rescue.
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=3\nB_OK=0\n"),
            want(Some("A"), true)
        );
        // A value that isn't a number is GRUB's 0: no 1, but under 3.
        assert_eq!(nb("ORDER=A B\nA_OK=yes\nA_TRY=0\n"), want(None, false));
        assert_eq!(nb("A_OK=1\nA_TRY=\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=1\nA_TRY=x\n"), want(Some("A"), false));
        // GRUB's strtol: 0x hex, a leading 0 octal, digits up to the first
        // that isn't one, a sign, leading blanks.
        assert_eq!(nb("A_OK=0x1\nA_TRY=0\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=01\nA_TRY=03\n"), want(Some("A"), true));
        assert_eq!(nb("A_OK=1x\nA_TRY=-5\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK= 1\nA_TRY=2\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=0X1\n"), want(None, false));
        // Missing keys take GRUB.CFG's `set`s (ORDER "A B", the rest 0).
        assert_eq!(nb("ORDER=A B\nA_OK=1\n"), want(Some("A"), false));
        assert_eq!(nb("B_OK=1\n"), want(Some("B"), false));
        // An ORDER word that isn't A or B is passed over; an empty ORDER
        // selects nothing, so the rescue.
        assert_eq!(nb("ORDER=C B\nB_OK=1\n"), want(Some("B"), false));
        assert_eq!(nb("ORDER=A C\nA_OK=1\nA_TRY=3\n"), want(Some("A"), true));
        assert_eq!(nb("ORDER=\nA_OK=1\n"), want(Some("A"), true));
        assert_eq!(nb("ORDER=B\nA_OK=1\n"), want(Some("A"), true));
        for (t, n) in [
            ("1", 1),
            ("", 0),
            ("  7", 7),
            ("-2", -2),
            ("0x1f", 31),
            ("010", 8),
            ("09", 9),
            ("0x", 0),
            ("99999999999999999999", i64::MAX),
            ("-99999999999999999999", i64::MIN),
        ] {
            assert_eq!(grub_number(t), n, "{t:?}");
        }
    }

    /// The constant is 1.8.1's GRUB.CFG itself, and its selection loop is
    /// the one `next_boot` follows.
    #[test]
    fn grub_cfg_is_the_releases() {
        assert_eq!(
            crate::bytes::sha256_hex(GRUB_CFG_TEXT.as_bytes()),
            GRUB_CFG_SHA256
        );
        for line in [
            "set ORDER=\"A B\"",
            "load_env",
            "for SLOT in $ORDER; do",
            "if [ \"$OK\" -eq 1 -a \"$TRY\" -lt 3 ]; then",
            "if [ \"$default\" -eq 99 ]; then",
            "save_env A_TRY A_OK B_TRY B_OK ORDER MACHINE_ID",
        ] {
            assert!(GRUB_CFG_TEXT.contains(line), "{line}");
        }
        let fallback = &GRUB_CFG_TEXT[GRUB_CFG_TEXT.find("-eq 99").unwrap()..];
        assert!(
            fallback.find("A_OK\" -eq 1").unwrap() < fallback.find("B_OK\" -eq 1").unwrap(),
            "B's rescue is the later `if`"
        );
    }

    #[test]
    fn reads_grub_cfg() {
        let e = grub_cfg_entries(GRUB_CFG_TEXT);
        let got: Vec<(Option<&str>, &str, Option<u32>, bool)> = e
            .iter()
            .map(|x| {
                (
                    x.slot.as_deref(),
                    x.partuuid.as_str(),
                    x.kernel_part,
                    x.rescue,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (Some("A"), GUIDS[2], Some(2), false),
                (Some("B"), GUIDS[4], Some(4), false),
                (Some("A"), GUIDS[2], Some(2), true),
                (Some("B"), GUIDS[4], Some(4), true),
            ]
        );
        assert!(grub_cfg_entries("menuentry x {\n  linux /vmlinuz root=/dev/sda1\n}\n").is_empty());
    }

    #[test]
    fn reads_cmdline() {
        let c = parse_cmdline(
            "BOOT_IMAGE=(hd0,gpt2)/bzImage rootwait systemd.machine_id=bba2 fsck.repair=yes console=tty1 quiet root=PARTUUID=8D3D53E3-6d49-4c38-8349-aff6859e82fd rauc.slot=A\n",
        );
        assert_eq!(c.rauc_slot.as_deref(), Some("A"));
        assert_eq!(c.root_partuuid.as_deref(), Some(GUIDS[2]));
        let c = parse_cmdline("root=/dev/sda2 rauc.slot=B");
        assert_eq!((c.rauc_slot.as_deref(), c.root_partuuid), (Some("B"), None));
        assert_eq!(
            (system_index("A"), system_index("B"), system_index("C")),
            (Some(2), Some(4), None)
        );
    }

    /// A partition's dump JSON as the installer makes partition I.
    fn part(i: usize, disk: &str) -> Value {
        let content = match i {
            0 => Obj::new()
                .set("type", "vfat")
                .set("uuid", FAT_SERIAL)
                .set("label", FAT_LABEL)
                .build(),
            6 => Obj::new()
                .set("type", "ext4")
                .set("label", NAMES[6])
                .build(),
            7 => Obj::new()
                .set("type", "ext4")
                .set("label", NAMES[7])
                .build(),
            _ => Value::Null,
        };
        Obj::new()
            .set("name", format!("{disk}p{}", i + 1))
            .set("number", i as u64 + 1)
            .set("type", TYPES[i].to_ascii_uppercase())
            .set("uuid", GUIDS[i].to_ascii_uppercase())
            .set("partlabel", NAMES[i])
            .set("size_bytes", 1u64 << 20)
            .set("content", content)
            .build()
    }

    fn disk(name: &str, parts: Vec<Value>) -> Value {
        Obj::new()
            .set("name", name)
            .set("partition_table", Obj::new().set("type", "gpt"))
            .set("partitions", parts)
            .build()
    }

    fn installer(name: &str) -> Value {
        disk(name, (0..8).map(|i| part(i, name)).collect())
    }

    fn codes(s: &Said) -> Vec<&'static str> {
        s.refusals.iter().map(|(c, _)| *c).collect()
    }

    /// The installer's eight are found, in order, whatever the case of
    /// their GUIDs; another disk beside it is left alone.
    #[test]
    fn finds_the_installers_layout() {
        let other = disk(
            "sda",
            vec![
                Obj::new()
                    .set("name", "sda1")
                    .set("number", 1u64)
                    .set("partlabel", "data")
                    .set("uuid", "11111111-0000-4000-8000-000000000001")
                    .set("type", LINUX_FS)
                    .build(),
            ],
        );
        let mut said = Said::default();
        let f = find(&[other, installer("nvme0n1")], &mut said).unwrap();
        assert!(said.refusals.is_empty(), "{:?}", said.refusals);
        assert_eq!(name(&f.disk), "nvme0n1");
        let got: Vec<Option<usize>> = f.parts.iter().map(role_of).collect();
        assert_eq!(got, (0..8).map(Some).collect::<Vec<_>>());
        assert!(may_be_zimaos_disk(&installer("x")));
    }

    /// Each fault of the layout refused, saying which.
    #[test]
    fn layout_refusals() {
        let cases: Vec<(Value, &str, &str)> = vec![
            (
                {
                    let mut d = installer("vda");
                    d.at_mut(&["partitions", "2"])
                        .unwrap()
                        .put("uuid", "8d3d53e3-0000-4000-8000-000000000000");
                    d
                },
                code::LAYOUT,
                "partition 3 (vdap3)",
            ),
            (
                {
                    let mut d = installer("vda");
                    d.at_mut(&["partitions", "5"])
                        .unwrap()
                        .put("partlabel", "bootstate");
                    d
                },
                code::LAYOUT,
                "named \"bootstate\"",
            ),
            (
                {
                    let mut d = installer("vda");
                    d.at_mut(&["partitions", "4"])
                        .unwrap()
                        .put("type", crate::parttable::ESP);
                    d
                },
                code::LAYOUT,
                "partition 5",
            ),
            (
                {
                    let mut p: Vec<Value> = (0..8).map(|i| part(i, "vda")).collect();
                    p.push(Obj::new().set("name", "vdap9").set("number", 9u64).build());
                    disk("vda", p)
                },
                code::LAYOUT,
                "other partitions besides the eight (vdap9)",
            ),
            (
                disk("vda", (0..7).map(|i| part(i, "vda")).collect()),
                code::LAYOUT,
                "no partition 8 (casaos-data)",
            ),
            (
                {
                    let mut d = installer("vda");
                    d.at_mut(&["partitions", "7", "content"])
                        .unwrap()
                        .put("type", "xfs");
                    d
                },
                code::LAYOUT,
                "holds xfs, not ext4",
            ),
            (
                {
                    let mut d = installer("vda");
                    d.at_mut(&["partition_table"]).unwrap().put("type", "dos");
                    d
                },
                code::LAYOUT,
                "not GPT",
            ),
        ];
        for (d, want, words) in cases {
            let mut said = Said::default();
            let _ = find(&[d], &mut said);
            assert_eq!(codes(&said), [want], "{words}: {:?}", said.refusals);
            assert!(said.refusals[0].1.contains(words), "{}", said.refusals[0].1);
        }
        // Two ZimaOS disks: init's get_device rule.
        let mut said = Said::default();
        assert!(find(&[installer("vda"), installer("vdb")], &mut said).is_none());
        assert_eq!(codes(&said), [code::DUPLICATE]);
        assert!(said.refusals[0].1.contains("vda, vdb"));
        // A disk with one fixed GUID only is ZimaOS's too.
        let stray = disk(
            "sdb",
            vec![
                Obj::new()
                    .set("name", "sdb1")
                    .set("number", 1u64)
                    .set("uuid", GUIDS[2])
                    .build(),
            ],
        );
        let mut said = Said::default();
        assert!(find(&[installer("vda"), stray], &mut said).is_none());
        assert_eq!(codes(&said), [code::DUPLICATE]);
        // A casaos-* name with a PARTUUID of its own isn't ZimaOS's: just
        // another disk, beside the installer's or alone.
        let named = disk(
            "sdc",
            vec![
                Obj::new()
                    .set("name", "sdc1")
                    .set("number", 1u64)
                    .set("partlabel", "casaos-data")
                    .set("uuid", "11111111-0000-4000-8000-000000000002")
                    .set("type", LINUX_FS)
                    .build(),
            ],
        );
        assert!(!may_be_zimaos_disk(&named));
        let mut said = Said::default();
        let f = find(&[named.clone(), installer("vda")], &mut said).unwrap();
        assert!(said.refusals.is_empty(), "{:?}", said.refusals);
        assert_eq!(name(&f.disk), "vda");
        let mut said = Said::default();
        assert!(find(&[named], &mut said).is_none());
        assert_eq!(codes(&said), [code::LAYOUT]);
        // None at all.
        let mut said = Said::default();
        assert!(find(&[disk("sda", vec![])], &mut said).is_none());
        assert_eq!(codes(&said), [code::LAYOUT]);
    }

    /// The raw rule: by name, type and GUID all three; p1-p6 live, p7 too
    /// offline, p8 never; nothing mounted read-write or held.
    #[test]
    fn raw_decisions() {
        let ro = Use {
            mounted: true,
            ..Use::default()
        };
        let rw = Use {
            mounted: true,
            rw: true,
            ..Use::default()
        };
        let held = Use {
            held: true,
            ..Use::default()
        };
        for i in 0..8 {
            let p = part(i, "vda");
            let live = decide(&p, Use::default(), RAW_LIVE);
            let off = decide(&p, Use::default(), RAW_OFFLINE);
            assert_eq!(matches!(live, Some(Pick::Image(_))), i < 6, "p{}", i + 1);
            assert_eq!(matches!(off, Some(Pick::Image(_))), i < 7, "p{}", i + 1);
            if let Some(Pick::Image(w)) = off {
                assert!(w.contains(NAMES[i]) && w.contains(GUIDS[i]), "{w}");
            }
        }
        // p3 as `/` (read-only) is raw; p1 read-write or held isn't.
        assert!(decide(&part(2, "vda"), ro, RAW_LIVE).is_some());
        assert!(decide(&part(0, "vda"), rw, RAW_LIVE).is_none());
        assert!(decide(&part(4, "vda"), held, RAW_LIVE).is_none());
        // Another system's partition named so, with its own GUID: not raw.
        let mut other = part(2, "vda");
        other.put("uuid", "8d3d53e3-0000-4000-8000-000000000000");
        assert!(decide(&other, Use::default(), RAW_OFFLINE).is_none());
        let mut other = part(2, "vda");
        other.put("partlabel", "system0");
        assert!(decide(&other, Use::default(), RAW_OFFLINE).is_none());
    }

    #[test]
    fn refusal_reads_boot_zimaos() {
        let v = Obj::new()
            .set(
                "boot",
                Obj::new().set("zimaos", Obj::new().set("refusals", vec!["a", "b"])),
            )
            .build();
        assert_eq!(refusal(&v).as_deref(), Some("a; b"));
        let v = Obj::new()
            .set(
                "boot",
                Obj::new().set("zimaos", Obj::new().set("refusals", Vec::<String>::new())),
            )
            .build();
        assert_eq!(refusal(&v), None);
        assert_eq!(refusal(&Obj::new().build()), None);
    }
}
