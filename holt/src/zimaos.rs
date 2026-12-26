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
//!   offline, anything of the disk mounted read-write, or no os-release in
//!   the squashfs of the slot GRUB boots next (`next_boot`: where grubenv
//!   selects none, GRUB's first menu entry, slot A's normal boot), or one
//!   whose `ID` isn't zimaos.  Live and offline, the raw partitions are
//!   marked (and hashed) only when nothing is refused.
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
/// The SHA-256 of 1.8.1's GRUB.CFG (the installer image's data/boot.vfat.gz,
/// zimaos-x86_64-1.8.1_installer.img's partition 2), whose slot selection
/// `next_boot` follows; the dump warns of any other (`code::GRUB_CFG_UNKNOWN`).
pub const GRUB_CFG_SHA256: &str =
    "4b38b1045db7f7a4ca975b3ba49671383a5775a92faa9f4da27f526980885a4b";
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
const MAX_TRY: i32 = 3;

/// The codes of boot.zimaos's refusals (`refusal_codes`, beside `refusals`,
/// in the same order) and of its warnings (`warning_codes`).
pub mod code {
    /// The disk isn't the installer's eight (names, types, PARTUUIDs,
    /// numbers; nothing else on it; GPT; p1 FAT, p7 and p8 ext4).
    pub const LAYOUT: &str = "layout";
    /// The fixed PARTUUIDs on more than one disk.
    pub const DUPLICATE: &str = "duplicate";
    /// Offline: dump --disk was given another disk beside `ZimaOS`'s.
    pub const OTHER_DISK: &str = "other_disk";
    /// p1 mounted read-write.
    pub const BOOT_RW: &str = "boot_rw";
    /// p2-p6 mounted read-write (offline: any of the eight).
    pub const MOUNTED: &str = "mounted";
    /// Device-mapper or md on one of the eight.
    pub const HELD: &str = "held";
    /// Live: `/` isn't the booted slot's squashfs, or the command line's
    /// `rauc.slot=` and `root=PARTUUID=` disagree.
    pub const SLOT: &str = "slot";
    /// Live: p7 isn't at /mnt/overlay.
    pub const OVERLAY_NOT_MOUNTED: &str = "overlay_not_mounted";
    /// Live: p8 isn't at `/var/lib/casaos_data`.
    pub const DATA_NOT_MOUNTED: &str = "data_not_mounted";
    /// Live: another disk is mounted over p7 or p8, where the backup reads it
    /// (`crate::covered`).
    pub const COVERED: &str = "covered";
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
    /// Offline: p8 was read and has no `.log` (ZimaOS never booted from
    /// the disk), which load refuses as it does `DATA_UNREAD`.
    pub const DATA_NO_LOG: &str = "data_no_log";
    pub const GRUB_CFG: &str = "grub_cfg";
    /// GRUB.CFG isn't 1.8.1's (`super::GRUB_CFG_SHA256`), whose slot
    /// selection `next_boot` follows.
    pub const GRUB_CFG_UNKNOWN: &str = "grub_cfg_unknown";
    /// grubenv selects no slot: GRUB boots its first menu entry (slot A's
    /// normal boot; `NextBoot::fallback`).
    pub const NEXT_BOOT_FALLBACK: &str = "next_boot_fallback";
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
/// it: commands/test.c's `grub_strtosl` (base 0), a `-` only as TEXT's
/// very first character, then `grub_strtoul`: blanks (space, tab, CR, LF)
/// passed over, `0x` hexadecimal, a leading `0` (before 0-7) octal, else
/// decimal, up to the first character that isn't a digit; 0 where there
/// is none (GRUB says "unrecognized number" and the test goes on with 0),
/// all ones past 64 bits (GRUB's "overflow is detected"); the unsigned
/// value negated after a `-`, and truncated to C's `int` (32 bits), as
/// `grub_strtosl` returns it.
pub fn grub_number(text: &str) -> i32 {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let rest = rest.trim_start_matches([' ', '\t', '\n', '\r']);
    let head = rest.as_bytes();
    let (base, digits) = match (head.first(), head.get(1)) {
        (Some(b'0'), Some(b'x')) => (16, &rest[2..]),
        (Some(b'0'), Some(second)) if (b'0'..=b'7').contains(second) => (8, rest),
        _ => (10, rest),
    };
    let mut value: u64 = 0;
    for ch in digits.chars() {
        let Some(digit) = ch.to_digit(base) else {
            break;
        };
        match value
            .checked_mul(u64::from(base))
            .and_then(|x| x.checked_add(u64::from(digit)))
        {
            Some(x) => value = x,
            None => {
                value = u64::MAX;
                break;
            }
        }
    }
    let value = if negative {
        value.wrapping_neg()
    } else {
        value
    };
    // C's conversion of the `unsigned long` to `int`: its low 32 bits.
    #[allow(clippy::cast_possible_truncation)]
    let low = value as u32;
    i32::from_ne_bytes(low.to_ne_bytes())
}

/// The menu entry GRUB boots when GRUB.CFG leaves `default` at 99 (out of
/// range: normal/menu.c's `run_menu` falls back to entry 0): 1.8.1's
/// first `menuentry`, slot A's normal boot.
pub const FIRST_ENTRY_SLOT: &str = "A";

/// The slot GRUB.CFG boots next with grubenv ENV, as 1.8.1's GRUB.CFG
/// selects it (`GRUB_CFG_SHA256`; `tests::GRUB_CFG_TEXT` is that file):
/// `set default=99`, `ORDER="A B"`, the OKs and TRYs 0 and `MACHINE_ID`
/// empty, then `load_env` (so a key grubenv lacks has that value); `for
/// SLOT in $ORDER`, the first A or B whose OK `-eq 1` and TRY `-lt 3`
/// (`grub_number`) boots, entry 0 or 1 (another word sets no OK or TRY of
/// its own, so it repeats the test the word before it failed: passed
/// over); else, `default` still 99, slot A's rescue shell (entry 2) if
/// `A_OK -eq 1`, then slot B's (entry 3) if `B_OK -eq 1` (B's wins, the
/// later `if`: rescue true); else `default` stays 99, which is past the
/// four entries, so GRUB boots the first one (`FIRST_ENTRY_SLOT`): slot
/// A's normal boot, `fallback` true.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NextBoot {
    pub slot: Option<String>,
    pub rescue: bool,
    /// No slot selected: `default` 99, GRUB's first menu entry.
    pub fallback: bool,
}

/// boot.zimaos.boot.grubenv.next_boot.note when `NextBoot::fallback`.
pub const FALLBACK_NOTE: &str =
    "default 99 out of range: GRUB boots the first menu entry (slot A, normal boot)";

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
        if num(&format!("{slot}_OK")) == 1 && num(&format!("{slot}_TRY")) < MAX_TRY {
            return NextBoot {
                slot: Some(slot.to_string()),
                rescue: false,
                fallback: false,
            };
        }
    }
    let rescue = if num("B_OK") == 1 {
        Some("B")
    } else if num("A_OK") == 1 {
        Some("A")
    } else {
        None
    };
    match rescue {
        Some(slot) => NextBoot {
            slot: Some(slot.to_string()),
            rescue: true,
            fallback: false,
        },
        None => NextBoot {
            slot: Some(FIRST_ENTRY_SLOT.to_string()),
            rescue: false,
            fallback: true,
        },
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
        if code == code::DATA_UNREAD || code == code::DATA_NO_LOG {
            sys.warn_refused(msg.clone(), None); // load/zimaos.rs: its gate needs p8's .log
        } else {
            sys.warn(msg.clone());
        }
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
    let Some((src, start)) = sys.open_part(&node(p), &node(disk), start) else {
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
                            .set("fallback", n.fallback)
                            .set("note", n.fallback.then_some(FALLBACK_NOTE))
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
    if v.get("read") == Some(&Value::Bool(true))
        && v.get("log") != Some(&Value::Bool(true))
        && sys.privileged
    {
        said.warn(sys, code::DATA_NO_LOG, format!("ZimaOS: {} (casaos-data) has no {DATA_LOG} (ZimaOS's /var/log, made on its first boot), which the restore's boot gate needs: ZimaOS never booted from this disk, and load refuses such a dump; boot it once, then dump and back up again", name(p)));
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
    if b.env.as_ref().map(next_boot).is_some_and(|n| n.fallback) {
        said.warn(sys, code::NEXT_BOOT_FALLBACK, format!("ZimaOS: grubenv selects no slot (neither has OK 1 and TRY under {MAX_TRY}, nor OK 1 for its rescue shell), so GRUB.CFG leaves default at 99, past its four entries, and GRUB boots the first: slot A's normal boot (p3); restored as it is"));
    }
    if let Some(sha) = s(&b.json, &["grub_cfg", "sha256"]).filter(|x| *x != GRUB_CFG_SHA256) {
        said.warn(sys, code::GRUB_CFG_UNKNOWN, format!("ZimaOS: {GRUB_CFG}'s SHA-256 is {sha}, not 1.8.1's ({GRUB_CFG_SHA256}): boot.zimaos's next_boot (and offline, the slot whose os-release is read) follows 1.8.1's slot selection, which this one may not; p1 is backed up raw as it is"));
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
    pub own: &'a crate::covered::OwnPlaces<'a>,
}

/// What `live_pre` found of a running `ZimaOS`, before its raw partitions
/// are marked: its refusals, the disk, the command line, p1.
pub struct LivePre {
    said: Said,
    found: Option<Found>,
    cmd: Cmdline,
    overlay_there: bool,
    data_there: bool,
    boot: Option<Boot>,
}

impl LivePre {
    /// Whether the live dump is refused: then its raw partitions are not
    /// marked (nor read for their SHA-256).
    pub fn refused(&self) -> bool {
        !self.said.refusals.is_empty()
    }
}

/// boot.zimaos of a running `ZimaOS` (os-release's ID), None for any other
/// system: `live_pre` of DISKS (not yet marked), then `live_with`.
pub fn live(sys: &Sys, i: &LiveInput<'_>) -> Option<Dump> {
    live_pre(sys, i.os_id, i.disks, i.mounts, i.own).map(|p| live_with(sys, p, i))
}

/// The refusals of a running `ZimaOS` (os-release's ID OS_ID; None for
/// any other system), all of them made before its raw partitions are
/// marked (`crate::report` marks them only when there are none, as
/// `offline` does): the layout, how the eight are in use, the slot, where
/// p7 and p8 are mounted (OWN: and that no other disk is over them), p1 and
/// its grubenv.
pub fn live_pre(
    sys: &Sys,
    os_id: Option<&str>,
    disks: &[Value],
    mounts: &[Mount],
    own: &crate::covered::OwnPlaces<'_>,
) -> Option<LivePre> {
    if os_id != Some(OS_ID) {
        return None;
    }
    let mut said = Said::default();
    let Some(f) = find(disks, &mut said) else {
        return Some(LivePre {
            said,
            found: None,
            cmd: Cmdline::default(),
            overlay_there: false,
            data_there: false,
            boot: None,
        });
    };
    check_use(&f, mounts, true, &mut said);
    // The slot: `/` the booted slot's squashfs, as the command line says.
    let cmd = sys
        .read("/proc/cmdline")
        .map(|t| parse_cmdline(&t))
        .unwrap_or_default();
    let root = mounts.iter().rev().find(|m| m.target == "/");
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
    let mut overlay_there = root_at(mounts, &f.parts[6], OVERLAY_AT);
    if !overlay_there {
        said.refuse(code::OVERLAY_NOT_MOUNTED, format!("ZimaOS: p7 ({}, {}) isn't mounted at {OVERLAY_AT}, where ZimaOS's init mounts it: not a running ZimaOS as this module knows it", name(&f.parts[6]), NAMES[6]));
    }
    let mut data_there = root_at(mounts, &f.parts[7], DATA_AT);
    if !data_there {
        said.refuse(code::DATA_NOT_MOUNTED, format!("ZimaOS: p8 ({}, {}) isn't mounted at {DATA_AT}, where ZimaOS mounts it: not a running ZimaOS as this module knows it", name(&f.parts[7]), NAMES[7]));
    }
    // Another disk over one of them: refused, and not read there.
    for (there, p, at) in [
        (&mut overlay_there, &f.parts[6], OVERLAY_AT),
        (&mut data_there, &f.parts[7], DATA_AT),
    ] {
        if !*there {
            continue;
        }
        if let Some(r) = own.refusal("ZimaOS", &name(p), at) {
            said.refuse(code::COVERED, r);
            *there = false;
        }
    }
    let boot = boot_read(sys, &f.disk, &f.parts[0]);
    check_boot(sys, &boot, &mut said);
    Some(LivePre {
        said,
        found: Some(f),
        cmd,
        overlay_there,
        data_there,
        boot: Some(boot),
    })
}

/// boot.zimaos of a running `ZimaOS` from what `live_pre` found (PRE), the
/// raw partitions marked in `i.disks` unless it refused.
#[allow(clippy::too_many_lines, clippy::needless_pass_by_value)]
pub fn live_with(sys: &Sys, pre: LivePre, i: &LiveInput<'_>) -> Dump {
    let LivePre {
        mut said,
        found,
        cmd,
        overlay_there,
        data_there,
        boot,
    } = pre;
    let (Some(f), Some(boot)) = (found, boot) else {
        return refused(true, &said);
    };
    // The eight again, as marked (their raw_partition) since live_pre.
    let f = find(i.disks, &mut Said::default()).unwrap_or(f);
    let slot = cmd.rauc_slot.clone();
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
        .filter(|x| !i.own.hides(&x.path))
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
    Dump {
        json,
        sources,
        raw_sources: Vec::new(),
        devices,
        boot_device: Some(name(&f.parts[0])),
        os: None,
        refusals,
    }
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

/// The disks of this machine (`host_disks`): each whole disk whose GPT
/// could be read, with those of its partitions' PARTUUIDs that are
/// `ZimaOS`'s fixed ones (`GUIDS`); and each that couldn't be read (or
/// whose PARTUUIDs are only its backup GPT's), with why.
pub type HostDisks = (Vec<(String, Vec<String>)>, Vec<(String, String)>);

/// How long `host_disks` waits for all the disks' tables: a dead nbd or
/// iSCSI disk can block a read for ever.
pub const HOST_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// What reading one disk's table gave: those of its GPT's PARTUUIDs that
/// are `GUIDS` (lower case, each once), if it has a GPT that could be
/// read; whether they are the primary GPT's (not the backup's, which may
/// be stale: the primary read short or is damaged); and a fault, if a
/// read fell short inside the disk, a read was larger than a table needs
/// (`TABLE_READ_MAX`), or the disk couldn't be opened.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableRead {
    pub uuids: Option<Vec<String>>,
    pub primary: bool,
    pub fault: Option<String>,
}

/// The largest single read `table_of` makes of a disk: a GPT's entry
/// array is 16 KiB on every disk a real installer made (128 entries of
/// 128 bytes); `crate::parttable` itself allows 16 MiB.
pub const TABLE_READ_MAX: usize = 1 << 20;

/// A source that remembers whether any read inside it came back short (an
/// I/O error: `ByteSource::read_at` gives fewer bytes then), and refuses
/// (gives nothing for) any read over `TABLE_READ_MAX` bytes.
struct ShortReads<'a> {
    inner: &'a dyn crate::bytes::ByteSource,
    short: std::cell::Cell<Option<u64>>,
    big: std::cell::Cell<Option<usize>>,
}

impl crate::bytes::ByteSource for ShortReads<'_> {
    fn size(&self) -> u64 {
        self.inner.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        if len > TABLE_READ_MAX {
            if self.big.get().is_none() {
                self.big.set(Some(len));
            }
            return Vec::new();
        }
        let b = self.inner.read_at(offset, len);
        let inside = offset
            .checked_add(len as u64)
            .is_some_and(|end| end <= self.inner.size());
        if b.len() < len && inside && self.short.get().is_none() {
            self.short.set(Some(offset));
        }
        b
    }
}

/// SRC's GPT in SS-byte sectors (`TableRead`): a read that falls short
/// inside SRC is a fault, whatever was read; so is a table whose entry
/// array is over `TABLE_READ_MAX` (never read).
pub fn table_of(src: &dyn crate::bytes::ByteSource, ss: u64) -> TableRead {
    let w = ShortReads {
        inner: src,
        short: std::cell::Cell::new(None),
        big: std::cell::Cell::new(None),
    };
    let gpt = crate::parttable::read_gpt(&w, ss);
    let uuids = gpt.as_ref().map(|g| {
        let mut u: Vec<String> = Vec::new();
        for p in &g.parts {
            let x = p.uuid.to_ascii_lowercase();
            if GUIDS.contains(&x.as_str()) && !u.contains(&x) {
                u.push(x);
            }
        }
        u
    });
    let fault = match (w.short.get(), w.big.get()) {
        (Some(at), _) => Some(format!(
            "a read at byte {at} came back short (an I/O error)"
        )),
        (None, Some(n)) => Some(format!(
            "its GPT's entry array ({n} bytes) is larger than bko-holt reads of a table ({TABLE_READ_MAX} bytes)"
        )),
        (None, None) => None,
    };
    TableRead {
        uuids,
        primary: gpt.is_some_and(|g| g.primary_ok),
        fault,
    }
}

/// `table_of` the device node PATH.  Not `Sys::open_dev`, which warns of
/// each node it can't open: one warning of ours says what that means here.
pub fn table_at(path: &std::path::Path, ss: u64) -> TableRead {
    match crate::bytes::FileSource::open(path) {
        Ok(src) => table_of(&src, ss),
        Err(e) => TableRead {
            uuids: None,
            primary: false,
            fault: Some(format!("it can't be opened ({e})")),
        },
    }
}

/// Whether the kernel partitioned the whole disk N: a `/sys/block/N/*/`
/// with a `partition` file.  A device it didn't (device-mapper, a loop
/// device without partition scanning, zram, md without partitions) gets
/// no PARTUUIDs from udev, so neither ZimaOS's init nor by-partuuid could
/// take one of its partitions.
fn partitioned(sys: &Sys, n: &str) -> bool {
    sys.list(&format!("/sys/block/{n}"))
        .iter()
        .any(|c| c.starts_with(n) && sys.exists(&format!("/sys/block/{n}/{c}/partition")))
}

/// Each disk of this machine (`/sys/block`) with a size that the kernel
/// partitioned (`partitioned`): its GPT's fixed PARTUUIDs, or why it
/// couldn't be read (it couldn't be opened, a read fell short inside it
/// before its primary GPT's PARTUUIDs were known, or no answer within
/// `HOST_READ_LIMIT`).  `offline` looks for the fixed PARTUUIDs on all of
/// them, not only on the disks `dump --disk` was given.
pub fn host_disks(sys: &Sys) -> HostDisks {
    host_disks_with(sys, HOST_READ_LIMIT, &read_command)
}

/// The hidden subcommand that reads one disk's table for `host_disks`, in
/// a process of its own (`read_gpt_main`); the first word of each line of
/// its answer.
pub const READ_GPT: &str = "zimaos-read-gpt";

/// How `host_disks` reads the table of the disk node PATH in SS-byte
/// sectors: this bko-holt again, as `bko-holt zimaos-read-gpt PATH SS`
/// (on Linux by `/proc/self/exe`, which still names this program where
/// its file has been replaced or deleted since it started).
#[cfg(not(test))]
pub fn read_command(path: &std::path::Path, ss: u64) -> std::process::Command {
    let proc_exe = std::path::Path::new("/proc/self/exe");
    let exe = if cfg!(target_os = "linux") && proc_exe.exists() {
        proc_exe.to_path_buf()
    } else {
        std::env::current_exe().unwrap_or_else(|_| "bko-holt".into())
    };
    let mut c = std::process::Command::new(exe);
    c.arg(READ_GPT).arg(path).arg(ss.to_string());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::arg0(&mut c, "bko-holt");
    c
}

/// In a test, this test binary running `tests::read_gpt_child` alone, which
/// answers as `bko-holt zimaos-read-gpt PATH SS` would
/// (`READ_GPT_CHILD`).
///
/// # Panics
///
/// Where this test binary has no path.
#[cfg(test)]
pub fn read_command(path: &std::path::Path, ss: u64) -> std::process::Command {
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args([
        "--exact",
        "zimaos::tests::read_gpt_child",
        "--nocapture",
        "--test-threads",
        "1",
    ])
    .env(tests::READ_GPT_CHILD, format!("{ss} {}", path.display()));
    c
}

/// T as `read_gpt_main` prints it: a `gpt` line where there is a GPT
/// (`primary` or `backup`, then its fixed PARTUUIDs: at most eight), a
/// `fault` line where a read fell short, and `done`.
pub fn answer_text(t: &TableRead) -> String {
    let mut out = String::new();
    if let Some(u) = &t.uuids {
        out.push_str(READ_GPT);
        out.push_str(if t.primary {
            " gpt primary"
        } else {
            " gpt backup"
        });
        for x in u {
            out.push(' ');
            out.push_str(x);
        }
        out.push('\n');
    }
    if let Some(f) = &t.fault {
        out.push_str(READ_GPT);
        out.push_str(" fault ");
        out.push_str(&f.replace(['\n', '\r'], " "));
        out.push('\n');
    }
    out.push_str(READ_GPT);
    out.push_str(" done\n");
    out
}

/// `answer_text` read back from a reader's output TEXT (lines of anything
/// else ignored); None without its `done` line, or with a `gpt` line that
/// says neither `primary` nor `backup`.
pub fn parse_answer(text: &str) -> Option<TableRead> {
    let mut t = TableRead::default();
    let mut done = false;
    for l in text.lines() {
        let Some(rest) = l.strip_prefix(READ_GPT).and_then(|r| r.strip_prefix(' ')) else {
            continue;
        };
        if rest == "done" {
            done = true;
        } else if let Some(u) = rest.strip_prefix("gpt ") {
            let mut w = u.split_whitespace();
            t.primary = match w.next() {
                Some("primary") => true,
                Some("backup") => false,
                _ => return None,
            };
            t.uuids = Some(w.map(str::to_string).collect());
        } else if let Some(f) = rest.strip_prefix("fault ") {
            t.fault = Some(f.to_string());
        }
    }
    done.then_some(t)
}

/// `bko-holt zimaos-read-gpt DEVICE SS` (not in the usage: `host_disks`
/// runs it, one process per disk, so that a read that never returns holds
/// up only that process, which it kills and leaves): DEVICE's GPT in
/// SS-byte sectors (a power of two, 512 to 65536: `table_at`), as
/// `answer_text`.  Exit 0, 2 on bad usage.
pub fn read_gpt_main(args: &[String]) -> u8 {
    let [dev, ss] = args else {
        eprintln!("usage: bko-holt {READ_GPT} DEVICE SECTOR-SIZE");
        return 2;
    };
    let Some(ss) = ss
        .parse::<u64>()
        .ok()
        .filter(|&n| (512..=65536).contains(&n) && n.is_power_of_two())
    else {
        eprintln!("bko-holt {READ_GPT}: bad sector size {ss:?}");
        return 2;
    };
    print!("{}", answer_text(&table_at(std::path::Path::new(dev), ss)));
    0
}

/// The most of a reader's answer `host_disks_with` keeps (a real one is
/// under 1 KiB); the rest is read and dropped, so the reader never blocks
/// on a full pipe.
const ANSWER_MAX: u64 = 64 << 10;

/// The `close_range(2)` syscall's number, where holt is built for that
/// architecture (none on the others: `cloexec_inherited` falls back to
/// fcntl on each descriptor).
#[cfg(target_os = "linux")]
const SYS_CLOSE_RANGE: Option<std::os::raw::c_long> = if cfg!(any(
    target_arch = "x86_64",
    target_arch = "aarch64",
    target_arch = "riscv64",
    target_arch = "x86",
    target_arch = "arm",
    target_arch = "powerpc64",
    target_arch = "s390x",
    target_arch = "loongarch64"
)) {
    Some(436)
} else {
    None
};

/// Sets C to mark every descriptor from 3 up close-on-exec in its child,
/// just before the exec: a reader stuck in a read of a dead disk then
/// holds none of the descriptors this process inherited without
/// `FD_CLOEXEC` (a shell's, a pipe of whatever started bko-holt).  Not
/// closed outright: std's own exec-error pipe is among them, and it must
/// stay open until the exec.  `close_range(3, ~0, CLOSE_RANGE_CLOEXEC)`
/// (Linux 5.11 on), else `fcntl(F_SETFD)` on each descriptor up to the
/// highest this process had open when C was set up.  The hook makes only
/// async-signal-safe calls (raw syscalls, no allocation).
#[cfg(target_os = "linux")]
fn cloexec_inherited(c: &mut std::process::Command) {
    use std::os::raw::{c_int, c_long, c_uint, c_ulong};
    use std::os::unix::process::CommandExt;
    // SAFETY: syscall(2) and fcntl(2) are variadic and have these
    // signatures in every Linux libc.
    unsafe extern "C" {
        fn syscall(n: c_long, ...) -> c_long;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }
    const CLOSE_RANGE_CLOEXEC: c_uint = 1 << 2;
    const F_SETFD: c_int = 2;
    const FD_CLOEXEC: c_int = 1;
    // The highest descriptor open now (read here, before the fork: the
    // hook can't allocate); 1023 where /proc can't say.
    let top: c_int = std::fs::read_dir("/proc/self/fd")
        .ok()
        .and_then(|d| {
            d.filter_map(|e| e.ok()?.file_name().to_str()?.parse::<c_int>().ok())
                .max()
        })
        .unwrap_or(1023)
        .min(1 << 20);
    let hook = move || {
        if let Some(nr) = SYS_CLOSE_RANGE {
            // SAFETY: close_range(3, ~0U, CLOSE_RANGE_CLOEXEC) takes plain
            // integers and only sets flags in this (the child's own) file
            // descriptor table; it fails (ENOSYS, EINVAL) harmlessly on a
            // kernel without it or without the flag.
            let rc = unsafe {
                syscall(
                    nr,
                    c_ulong::from(3u32),
                    c_ulong::from(c_uint::MAX),
                    c_ulong::from(CLOSE_RANGE_CLOEXEC),
                )
            };
            if rc == 0 {
                return Ok(());
            }
        }
        for fd in 3..=top {
            // SAFETY: fcntl(fd, F_SETFD, FD_CLOEXEC) takes plain integers;
            // on a descriptor that isn't open it fails with EBADF, which
            // is ignored.
            let _ = unsafe { fcntl(fd, F_SETFD, FD_CLOEXEC) };
        }
        Ok(())
    };
    // SAFETY: the hook runs in the child between fork and exec, where only
    // async-signal-safe calls are allowed: it makes raw syscalls on
    // integers it owns (copied in), and allocates and locks nothing.
    unsafe {
        c.pre_exec(hook);
    }
}

/// One table reader `host_disks_with` started: its disk, the process, its
/// answer as a thread reads it (whole once the reader closes its output),
/// and how it exited.
struct Reader {
    n: String,
    child: std::process::Child,
    rx: std::sync::mpsc::Receiver<Vec<u8>>,
    text: Option<Vec<u8>>,
    status: Option<std::process::ExitStatus>,
}

/// `host_disks`, each table read by a process of its own (COMMAND's for
/// the node and its sector size, whose output `parse_answer` reads, a
/// thread per reader draining it so that no size of answer can block the
/// reader), all of them within LIMIT.  A process that hasn't answered by
/// then is killed and left (never waited on: one blocked in a read of a
/// dead disk can't die until the read returns, which may be never, and
/// this process ends without it); those that answered are reaped.
#[allow(clippy::too_many_lines)]
pub fn host_disks_with(
    sys: &Sys,
    limit: std::time::Duration,
    command: &dyn Fn(&std::path::Path, u64) -> std::process::Command,
) -> HostDisks {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc::TryRecvError;
    let (mut out, mut unread) = (Vec::new(), Vec::new());
    if !sys.privileged {
        return (out, unread);
    }
    let mut jobs = Vec::new();
    for n in sys.list("/sys/block") {
        if !crate::sys::safe_dev_name(&n) {
            continue;
        }
        let size = sys
            .read_trim(&format!("/sys/block/{n}/size"))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        if size == 0 || !partitioned(sys, &n) {
            continue; // an empty drive, or no partitions the kernel made
        }
        let ss = sys
            .read_trim(&format!("/sys/block/{n}/queue/logical_block_size"))
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(512)
            .max(512);
        jobs.push((n.clone(), sys.p(&format!("/dev/{n}")), ss));
    }
    let deadline = std::time::Instant::now() + limit;
    let mut running: Vec<Reader> = Vec::new();
    // Killed, to be reaped if they die at once.
    let mut dropped: Vec<std::process::Child> = Vec::new();
    for (n, path, ss) in jobs {
        let mut cmd = command(&path, ss);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(target_os = "linux")]
        cloexec_inherited(&mut cmd);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            // No process to be had: no table read, said so.
            Err(e) => {
                unread.push((n, format!("no process could be started to read it ({e})")));
                continue;
            }
        };
        let Some(mut o) = child.stdout.take() else {
            let _ = child.kill();
            unread.push((n, "its reader has no output to read".into()));
            dropped.push(child);
            continue;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let drain = std::thread::Builder::new()
            .name(format!("{READ_GPT} {n}"))
            .spawn(move || {
                let mut b = Vec::new();
                let _ = (&mut o).take(ANSWER_MAX).read_to_end(&mut b);
                let _ = std::io::copy(&mut o, &mut std::io::sink());
                let _ = tx.send(b);
            });
        if let Err(e) = drain {
            let _ = child.kill();
            unread.push((n, format!("its reader's answer couldn't be read ({e})")));
            dropped.push(child);
            continue;
        }
        running.push(Reader {
            n,
            child,
            rx,
            text: None,
            status: None,
        });
    }
    let mut answers = Vec::new();
    loop {
        // One whole pass after the deadline too, before any is killed.
        let last = std::time::Instant::now() >= deadline;
        let mut still = Vec::new();
        for mut r in running {
            if r.text.is_none() {
                match r.rx.try_recv() {
                    Ok(b) => r.text = Some(b),
                    // The drain thread died without a word: nothing read.
                    Err(TryRecvError::Disconnected) => r.text = Some(Vec::new()),
                    Err(TryRecvError::Empty) => {}
                }
            }
            if r.status.is_none() {
                match r.child.try_wait() {
                    Ok(s) => r.status = s,
                    Err(e) => {
                        let _ = r.child.kill();
                        unread.push((r.n, format!("its reader couldn't be waited on ({e})")));
                        dropped.push(r.child);
                        continue;
                    }
                }
            }
            match (&r.text, r.status) {
                // It has exited and its output is closed: all it wrote is
                // read.
                (Some(t), Some(status)) => {
                    answers.push((r.n, parse_answer(&String::from_utf8_lossy(t)).ok_or(status)));
                }
                _ => still.push(r),
            }
        }
        running = still;
        if running.is_empty() || last {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // Past the limit: killed, reaped if it dies at once, else left (to
    // init, once this process ends; its drain thread with it).
    for mut r in running {
        let _ = r.child.kill();
        unread.push((r.n, format!("no answer to its reads within {limit:?}")));
        dropped.push(r.child);
    }
    let grace = std::time::Instant::now() + std::time::Duration::from_millis(100);
    while !dropped.is_empty() && std::time::Instant::now() < grace {
        dropped.retain_mut(|c| !matches!(c.try_wait(), Ok(Some(_)) | Err(_)));
        if !dropped.is_empty() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    for (n, got) in answers {
        let TableRead {
            uuids,
            primary,
            fault,
        } = match got {
            Ok(t) => t,
            Err(status) => {
                unread.push((n, format!("its reader gave no answer ({status})")));
                continue;
            }
        };
        // Its PARTUUIDs, known (the primary GPT's) or the backup's (may be
        // stale): looked at either way.
        let from_backup = uuids.is_some() && !primary;
        if let Some(u) = uuids {
            out.push((n.clone(), u));
        }
        match fault {
            // The primary GPT's PARTUUIDs known, a later read (the
            // backup's) short: no warning (review M4).
            Some(_) if primary => {}
            Some(why) if from_backup => unread.push((
                n,
                format!("{why}; the PARTUUIDs looked at are its backup GPT's, which may be stale"),
            )),
            Some(why) => unread.push((n, why)),
            None => {}
        }
    }
    (out, unread)
}

/// The kernel names of the devices under the whole disks NAMES
/// (`/sys/block/N/slaves`, all the way down): a multipath or md device's
/// paths and members, the same disk as the one `dump --disk` was given.
fn under(sys: &Sys, names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut todo: Vec<String> = names.to_vec();
    while let Some(n) = todo.pop() {
        if !crate::sys::safe_dev_name(&n) {
            continue;
        }
        for m in sys.list(&format!("/sys/block/{n}/slaves")) {
            if !out.contains(&m) && !names.contains(&m) {
                out.push(m.clone());
                todo.push(m);
            }
        }
    }
    out
}

/// The kernel name of the disk node PATH (`/dev/disk/by-id/...` too, as
/// the system has it: the link followed).
pub(crate) fn kernel_name(sys: &Sys, path: &str) -> String {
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
pub fn offline_with(sys: &Sys, disks: &mut [Value], (host, unread): &HostDisks) -> Option<Dump> {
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
    // Another disk given beside ZimaOS's: the backup reads ZimaOS's one
    // disk, so that one would be left out without a word.
    let others: Vec<String> = disks
        .iter()
        .map(node)
        .filter(|d| *d != node(&f.disk))
        .collect();
    if !others.is_empty() {
        said.refuse(code::OTHER_DISK, format!("ZimaOS: dump --disk was given {} besides ZimaOS's disk {}: a ZimaOS backup is of its one disk, and the other would be left out of it; dump the ZimaOS disk alone (bko-holt dump --disk {})", others.join(", "), node(&f.disk), node(&f.disk)));
    }
    check_use(&f, &mounts, false, &mut said);
    // The fixed PARTUUIDs on a disk of this machine not given to dump
    // --disk: udev's by-partuuid, and the restored system's init, may take
    // that one.
    // A device-mapper (multipath) or md disk given: its paths or members
    // are that disk, not others.
    let mut given: Vec<String> = disks
        .iter()
        .flat_map(|d| [name(d), kernel_name(sys, &node(d))])
        .collect();
    given.extend(under(sys, &given));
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
    for (d, why) in unread.iter().filter(|(d, _)| !given.contains(d)) {
        said.warn(sys, code::HOST_DISK_UNREAD, format!("ZimaOS: /dev/{d} couldn't be read ({why}), so whether it carries ZimaOS's fixed PARTUUIDs too isn't known: detach it before the restored system's first boot if it does"));
    }
    let boot = boot_read(sys, &f.disk, &f.parts[0]);
    check_boot(sys, &boot, &mut said);
    // The slot GRUB boots next: its squashfs's os-release says what this
    // is (where grubenv selects none, GRUB's first entry, slot A's: warned
    // in check_boot).
    let next = boot.env.as_ref().map(next_boot).unwrap_or_default();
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
    if let Some(r) = sys.restore_refused() {
        out.put("restore_refused", r);
    }
    out.build()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `ZimaOS` 1.8.1's GRUB.CFG, whole and byte for byte: EFI/BOOT/GRUB.CFG
    /// of the installer image's data/boot.vfat.gz
    /// (zimaos-x86_64-1.8.1_installer.img, partition 2), SHA-256
    /// `super::GRUB_CFG_SHA256`.  `next_boot` follows its selection loop.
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
            fallback: false,
        };
        // No slot selected: default stays 99, GRUB boots entry 0, slot A.
        let first = NextBoot {
            slot: Some("A".into()),
            rescue: false,
            fallback: true,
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
        assert_eq!(nb("ORDER=A B\nA_OK=0\nB_OK=0\n"), first);
        // The review's case: A not good, tried out; B never good.
        assert_eq!(nb("ORDER=A B\nA_OK=0\nA_TRY=3\nB_OK=0\n"), first);
        assert_eq!(nb("ORDER=\nA_OK=0\nB_OK=0\n"), first);
        assert_eq!(nb("ORDER=C D\nA_OK=0\nB_OK=2\n"), first);
        // Only A good but used up: A's rescue.
        assert_eq!(
            nb("ORDER=A B\nA_OK=1\nA_TRY=3\nB_OK=0\n"),
            want(Some("A"), true)
        );
        // A value that isn't a number is GRUB's 0: no 1, but under 3.
        assert_eq!(nb("ORDER=A B\nA_OK=yes\nA_TRY=0\n"), first);
        assert_eq!(nb("A_OK=1\nA_TRY=\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=1\nA_TRY=x\n"), want(Some("A"), false));
        // GRUB's grub_strtosl: 0x hex, a leading 0 octal, digits up to the
        // first that isn't one, a sign (first character only), leading
        // blanks after it.
        assert_eq!(nb("A_OK=0x1\nA_TRY=0\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=01\nA_TRY=03\n"), want(Some("A"), true));
        assert_eq!(nb("A_OK=1x\nA_TRY=-5\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK= 1\nA_TRY=2\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK=0X1\n"), first);
        // A blank before the sign: no number, 0.
        assert_eq!(nb("A_OK=1\nA_TRY= -5\n"), want(Some("A"), false));
        assert_eq!(nb("A_OK= -1\nB_OK=0\n"), first);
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
            ("\t\n\r 7", 7),
            ("\x0b7", 0),
            ("-2", -2),
            ("- 2", -2),
            (" -2", 0),
            ("--2", 0),
            ("0x1f", 31),
            ("010", 8),
            ("09", 9),
            ("0x", 0),
            // Past 64 bits, all ones; then C's int, the low 32 bits.
            ("99999999999999999999", -1),
            ("-99999999999999999999", 1),
            ("4294967297", 1),
            ("2147483648", i32::MIN),
            ("-4294967295", 1),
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
        // The menu's entries, as `next_boot` numbers them: INDEX 0 and 1
        // slot A's and B's normal boots, 2 and 3 their rescue shells; four
        // only, so a `default` left at 99 is out of range and GRUB's
        // run_menu boots entry 0, slot A's normal boot (FIRST_ENTRY_SLOT).
        assert!(GRUB_CFG_TEXT.starts_with("set default=99\n"));
        for line in [
            "INDEX=0\n        OK=$A_OK",
            "INDEX=1\n        OK=$B_OK",
            "default=$INDEX",
            "if [ \"$A_OK\" -eq 1 ]; then\n        default=2",
            "if [ \"$B_OK\" -eq 1 ]; then\n        default=3",
        ] {
            assert!(GRUB_CFG_TEXT.contains(line), "{line}");
        }
        let titles: Vec<&str> = GRUB_CFG_TEXT
            .lines()
            .filter(|l| l.trim_start().starts_with("menuentry "))
            .collect();
        assert_eq!(titles.len(), 4, "{titles:?}");
        assert!(
            titles[0].starts_with("menuentry \"Slot A (OK="),
            "{titles:?}"
        );
        let e = grub_cfg_entries(GRUB_CFG_TEXT);
        assert_eq!(e.len(), titles.len());
        assert_eq!(
            (e[0].slot.as_deref(), e[0].rescue, e[0].partuuid.as_str()),
            (Some(FIRST_ENTRY_SLOT), false, GUIDS[2])
        );
        assert_eq!(
            [e[2].slot.as_deref(), e[3].slot.as_deref()],
            [Some("A"), Some("B")]
        );
        assert!(e[2].rescue && e[3].rescue);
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

    /// A disk's table read for the host scan: a read that falls short
    /// inside the disk (EIO) is a fault, whatever GPT was read; a read past
    /// its end is not.  Only the fixed PARTUUIDs, each once; whether they
    /// are the primary GPT's or the backup's (review M-a); an entry array
    /// over `TABLE_READ_MAX` never read, a fault.
    #[test]
    fn table_of_says_short_reads() {
        use crate::bytes::{ByteSource, MemSource};
        /// Every read touching bytes A..B gives nothing (EIO there).
        struct Eio(Vec<u8>, u64, u64);
        impl ByteSource for Eio {
            fn size(&self) -> u64 {
                self.0.len() as u64
            }
            fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
                if offset < self.2 && offset + len as u64 > self.1 {
                    return Vec::new();
                }
                MemSource(self.0.clone()).read_at(offset, len)
            }
        }
        let mut img = vec![0u8; 4096 * 512];
        crate::parttable::build::write_gpt(
            &mut img,
            512,
            &crate::parttable::build::GptSpec {
                disk_guid: "11111111-0000-4000-8000-000000000000",
                parts: vec![
                    (LINUX_FS, GUIDS[2], 2048, 2999, 0, NAMES[2]),
                    (
                        LINUX_FS,
                        "11111111-0000-4000-8000-000000000001",
                        3000,
                        3499,
                        0,
                        "data",
                    ),
                    (
                        LINUX_FS,
                        &GUIDS[2].to_ascii_uppercase(),
                        3500,
                        4000,
                        0,
                        NAMES[2],
                    ),
                ],
            },
        );
        let whole = TableRead {
            uuids: Some(vec![GUIDS[2].to_string()]),
            primary: true,
            fault: None,
        };
        assert_eq!(table_of(&MemSource(img.clone()), 512), whole);
        let end = img.len() as u64;
        let t = table_of(&Eio(img.clone(), 512, end), 512);
        assert_eq!(t.uuids, None);
        assert_eq!(
            t.fault.as_deref(),
            Some("a read at byte 512 came back short (an I/O error)")
        );
        // The backup header unreadable, the primary whole: the GPT, and
        // the fault.
        let t = table_of(&Eio(img.clone(), 4095 * 512, end), 512);
        assert_eq!(t.uuids, whole.uuids);
        assert!(t.primary && t.fault.is_some(), "{t:?}");
        // The primary header unreadable, the backup whole: the backup's
        // PARTUUIDs, not the primary's, and the fault.
        let t = table_of(&Eio(img.clone(), 512, 1024), 512);
        assert_eq!(t.uuids, whole.uuids);
        assert!(!t.primary, "{t:?}");
        assert_eq!(
            t.fault.as_deref(),
            Some("a read at byte 512 came back short (an I/O error)")
        );
        // The primary damaged (its CRC), every read whole: the backup's,
        // no fault (the kernel takes the backup then too).
        let mut bad = img.clone();
        bad[512 + 40] ^= 0xff;
        let t = table_of(&MemSource(bad), 512);
        assert_eq!(t.uuids, whole.uuids);
        assert!(!t.primary && t.fault.is_none(), "{t:?}");
        // A disk too small for a table: no reads inside it fall short.
        assert_eq!(
            table_of(&MemSource(vec![0u8; 1024]), 512),
            TableRead::default()
        );
        // An entry array over the cap: never read, a fault.
        let w = ShortReads {
            inner: &MemSource(img.clone()),
            short: std::cell::Cell::new(None),
            big: std::cell::Cell::new(None),
        };
        assert!(w.read_at(1024, TABLE_READ_MAX + 1).is_empty());
        assert_eq!(w.read_at(1024, 16).len(), 16);
        assert_eq!(w.big.get(), Some(TABLE_READ_MAX + 1));
        assert_eq!(w.short.get(), None);
    }

    /// The real reader's open that fails: a fault, no GPT.
    #[test]
    fn table_at_says_a_failed_open() {
        let t = table_at(std::path::Path::new("/nonexistent/bko-holt-sdn"), 512);
        assert_eq!(t.uuids, None);
        assert!(
            t.fault
                .as_deref()
                .is_some_and(|f| f.starts_with("it can't be opened (")),
            "{t:?}"
        );
    }

    /// Set (to "SS PATH") in `read_gpt_child`'s process (`read_command`).
    pub(super) const READ_GPT_CHILD: &str = "BKO_HOLT_TEST_ZIMAOS_READ_GPT";

    /// In a process of this test binary that `read_command` started: what
    /// `bko-holt zimaos-read-gpt PATH SS` prints.  A no-op otherwise.
    #[test]
    fn read_gpt_child() {
        let Some(job) = std::env::var_os(READ_GPT_CHILD) else {
            return;
        };
        let job = job.to_string_lossy().into_owned();
        let (ss, path) = job.split_once(' ').unwrap();
        // libtest's "test NAME ... " has no newline yet.
        println!();
        assert_eq!(read_gpt_main(&[path.to_string(), ss.to_string()]), 0);
    }

    /// The reader's answer, printed and read back; usage.
    #[test]
    fn read_gpt_answers() {
        for t in [
            TableRead::default(),
            TableRead {
                uuids: Some(vec![]),
                primary: true,
                fault: None,
            },
            TableRead {
                uuids: Some(vec![]),
                primary: false,
                fault: None,
            },
            TableRead {
                uuids: Some(vec![GUIDS[0].into(), GUIDS[2].into()]),
                primary: true,
                fault: Some("a read at byte 9 came back short\n(an I/O error)".into()),
            },
            TableRead {
                uuids: Some(vec![GUIDS[0].into()]),
                primary: false,
                fault: Some("a read at byte 512 came back short (an I/O error)".into()),
            },
            TableRead {
                uuids: None,
                primary: false,
                fault: Some("it can't be opened (No such file or directory (os error 2))".into()),
            },
        ] {
            let text = format!("running 1 test\n{}test result: ok\n", answer_text(&t));
            let mut want = t.clone();
            want.fault = want.fault.map(|f| f.replace('\n', " "));
            assert_eq!(parse_answer(&text), Some(want), "{text}");
        }
        assert_eq!(parse_answer("zimaos-read-gpt gpt a\n"), None);
        // A gpt line that says neither primary nor backup: no answer.
        assert_eq!(
            parse_answer("zimaos-read-gpt gpt a\nzimaos-read-gpt done\n"),
            None
        );
        assert_eq!(parse_answer(""), None);
        assert_eq!(read_gpt_main(&[]), 2);
        assert_eq!(read_gpt_main(&["/dev/null".into(), "x".into()]), 2);
        assert_eq!(read_gpt_main(&["/dev/null".into(), "0".into()]), 2);
        // A sector size that isn't a power of two from 512 to 65536.
        for ss in ["520", "256", "131072", "18446744073709551615"] {
            assert_eq!(read_gpt_main(&["/dev/null".into(), ss.into()]), 2, "{ss}");
        }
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
