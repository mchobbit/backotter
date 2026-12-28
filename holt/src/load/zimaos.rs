//! `load` for `ZimaOS` 1.8 (docs/design/zimaos.md, "Plan for BackShot1 and
//! bko-holt", items 4-6; the dump side is `crate::zimaos`).
//!
//! - **Partition**: the installer's GPT as the dump has it (the generic
//!   stage writes every partition's number, start, size, type, PARTUUID and
//!   name); `zimaos_problems` holds the plan to it: the eight by name, type
//!   and fixed PARTUUID, nothing else on the disk, every start the dump's,
//!   p1-p7 the dump's size, and p8 too unless `--fit-largest` or `--fit`
//!   fits that disk (decision 4).
//! - **Format**: p1-p6 (p7 too, offline) are raw partitions, which format
//!   leaves alone; p7 (live) and p8 are made with the dump's UUID, label and
//!   features (orphan_file, metadata_csum_seed: the installer's
//!   mke2fs.conf) by the generic `mke2fs`.
//! - **Mount**: p7 at /mnt/overlay (live only) and p8 at
//!   /var/lib/casaos_data, the backup's tree; no `/`, no fstab.
//! - **Restore**: p7's `work_etc` restored empty (live: overlayfs's
//!   scratch); the raw partitions written byte for byte and checked by
//!   their SHA-256 (`load::rawvol`).
//! - **Boot**: regenerates nothing (no chroot, no grub-install, no
//!   initramfs).  `bko-holt zimaos-check` reads the target's own GPT (in
//!   its own logical sector size), every raw partition and the restored p1
//!   (not mounted) and holds them to the dump: the eight, each raw
//!   partition's SHA-256 (so a restore whose raw writes broke off, its
//!   marker already restored by the archiver, never gets this far),
//!   grubenv's keys (the slots' state, MACHINE_ID: kept, so no first boot),
//!   GRUB.CFG and its `root=PARTUUID`s, the FAT serial and label.  Any
//!   mismatch fails the stage before the NVRAM entry, which is made as
//!   legacy-installer's `register_uefi_boot_entry` makes it (the old
//!   "ZimaOS" ones deleted first); the log goes to p8's `.bko-holt`
//!   (/DATA/.bko-holt), never into p7's `upper_etc`.  The check reads about
//!   the raw partitions' size.  It can't tell a restore that broke off from
//!   a restored system that has booted since (GRUB and mark-good rewrite
//!   p1's grubenv, p7 changes on every boot), so a raw partition that isn't
//!   the dump's always fails it, with both remedies: the restore stage
//!   again for the one, nothing restored again for the other (and, where
//!   the plan makes it, the NVRAM entry's `efibootmgr` command to run by
//!   hand).
//! - **Refused**: `--new-uuids`; a dump that refused the system; a plan
//!   whose table isn't the installer's as the dump has it; another disk
//!   whose files aren't in the backup (load/unbacked.rs, as on the other
//!   systems whose backup is their own tree: `--leave-out-disk` leaves it
//!   out); and, at plan time (`host_problems`), any disk on this machine
//!   other than the targets carrying one of the fixed PARTUUIDs: `ZimaOS`'s
//!   init needs exactly one (sulogin otherwise).

use super::commands::{Builder, Cmd, efi_dedupe, log_copy};
use super::layout::Layout;
use crate::bytes::ByteSource;
use crate::json::Value;
use crate::zimaos::{
    DATA_AT, DATA_LOG, ETC_STATE, FALLBACK, GRUB_CFG, GRUBENV, GRUBENV_KEYS, GUIDS, LOG_DIR, NAMES,
    NVRAM_LABEL, NVRAM_LOADER, OVERLAY_AT, RAW_LIVE, RAW_OFFLINE, TYPES, UPPER, WORK,
};

/// What a restored tree has once the restore is done, the boot stage's gate
/// (`crate::other::restored_marker`): live, p7's `upper_etc` (the dump says
/// it is there: `overlay.upper_etc`); offline (p7 raw, not in the tree),
/// p8's `.log`, which `ZimaOS` binds at /var/log on every boot (the dump
/// says whether it is there: `data.log`; a dump without it is refused, so
/// the gate always opens after a complete restore).
pub const MARKER_LIVE: &str = "mnt/overlay/upper_etc";
pub const MARKER_OFFLINE: &str = "var/lib/casaos_data/.log";
/// Where the boot stage's log goes: p8's `.bko-holt` (decision 9).
pub const LOG: &str = "var/lib/casaos_data/.bko-holt";

/// The layout's boot.zimaos, when the source is `ZimaOS`.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "zimaos"])
        .filter(|z| z.as_object().is_some())
}

/// V's text under the key K.
fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// The texts of the list V; none where it is no list.
fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Whether V has `true` at PATH: anything else there, or nothing, is a no.
fn is_true(v: &Value, path: &[&str]) -> bool {
    v.at(path) == Some(&Value::Bool(true))
}

/// Whether the dump was made on the running system (p7 as files there).
pub fn live(z: &Value) -> bool {
    z.get_bool("live") == Some(true)
}

/// `restored_marker` of LAYOUT.
pub fn marker(layout: &Value) -> &'static str {
    if of(layout).is_some_and(live) {
        MARKER_LIVE
    } else {
        MARKER_OFFLINE
    }
}

/// How many partitions, from p1, the dump took raw.
fn raw_n(z: &Value) -> usize {
    if live(z) { RAW_LIVE } else { RAW_OFFLINE }
}

/// boot.zimaos.partitions' entry of partition I (0 for p1).
pub fn part(z: &Value, i: usize) -> Option<&Value> {
    let number = i as u64 + 1;
    z.get_arr("partitions")?
        .iter()
        .find(|p| p.get_u64("number") == Some(number))
}

/// The partition `--fit-largest` and `--fit` change on source disk DISK of
/// a `ZimaOS` layout V: casaos-data (p8), by its kernel name, whatever the
/// raw partitions' sizes (decision 4: p1-p7 come back byte for byte and
/// exactly so big); None on any other layout, or any other disk
/// (`crate::load::fit`'s `largest` and its fit go by it).
pub fn fit_partition(v: &Value, disk: &str) -> Option<String> {
    // autorewritten
    let p8 = s(part(of(v)?, 7)?, "device")?;
    let on_disk = v
        .arr_at(&["storage", "disks"])
        .iter()
        .find(|d| d.get_str("name") == Some(disk))?
        .get_arr("partitions")?;
    on_disk
        .iter()
        .any(|p| p.get_str("name") == Some(&p8))
        .then_some(p8)
}

/// The tree's mounts: (index, where), p7 only live.
fn tree(z: &Value) -> Vec<(usize, &'static str)> {
    if live(z) {
        vec![(6, OVERLAY_AT), (7, DATA_AT)]
    } else {
        vec![(7, DATA_AT)]
    }
}

/// The layout's disk holding p1 (by the dump's device name): `ZimaOS`'s.
pub(crate) fn disk_of<'a>(layout: &'a Layout, z: &Value) -> Option<&'a super::layout::Disk> {
    let p1 = part(z, 0)?.get_str("device")?;
    layout
        .disks
        .iter()
        .find(|d| d.parts.iter().any(|p| p.name == p1))
}

/// The dump's raw images of the eight (`crate::rawpart::of_layout`), by
/// fixed PARTUUID: (index, size in bytes, SHA-256).
fn raw_wants(layout: &Value) -> Vec<(usize, Option<u64>, Option<String>)> {
    crate::rawpart::of_layout(layout)
        .into_iter()
        .filter_map(|(_, partuuid, image)| {
            let i = GUIDS.iter().position(|g| *g == partuuid)?;
            Some((i, image.get_u64("size_bytes"), s(&image, "sha256")))
        })
        .collect()
}

/// The dump's partition table of the layout's disk holding p1, checked
/// against the installer's and the dump's own record (boot.zimaos):
/// GPT, the eight and nothing else, each by name, type and fixed PARTUUID,
/// every start the dump's, p1-p7 its size, p8 too unless FITTED.  Each
/// fault, in words.
pub fn table_faults(z: &Value, d: &super::layout::Disk, fitted: bool) -> Vec<String> {
    // autorewritten
    let mut faults = Vec::new();
    if d.table.as_ref().map(|t| t.kind) != Some(super::layout::TableKind::Gpt) {
        faults.push(format!("{}'s partition table isn't GPT", d.name));
    }
    for (i, name) in NAMES.into_iter().enumerate() {
        let n = i + 1;
        let Some(p) = d.parts.iter().find(|p| p.number as usize == n) else {
            faults.push(format!("{} has no partition {n} ({name})", d.name));
            continue;
        };

        let label = p.label.as_deref().unwrap_or("");
        let ptype = p.ptype.to_ascii_lowercase();
        let uuid = p.uuid.as_deref().unwrap_or("").to_ascii_lowercase();
        if label != name || ptype != TYPES[i] || uuid != GUIDS[i] {
            faults.push(format!(
                "partition {n} ({}) is named {label:?}, of type {ptype}, PARTUUID {uuid}: the installer's is {name}, {}, {}",
                p.name, TYPES[i], GUIDS[i]
            ));
        }

        let Some(dumped) = part(z, i) else {
            faults.push(format!("boot.zimaos has no partition {n}"));
            continue;
        };
        // A place past u64 is a fault too, whatever the dump has.
        let start = p.start_lba.checked_mul(d.sector_size);
        let want = dumped.get_u64("start_bytes");
        if start.is_none() || start != want {
            let byte = |at: Option<u64>| at.map_or("?".into(), |b| b.to_string());
            faults.push(format!(
                "{name} (p{n}) starts at byte {} in this plan, at {} in the dump",
                byte(start),
                byte(want)
            ));
        }
        let is_p8 = n == 8;
        let size = p.sectors.checked_mul(d.sector_size);
        let want = dumped.get_u64("size_bytes");
        if !(is_p8 && fitted) && (size.is_none() || size != want) {
            let human = |size: Option<u64>| size.map_or("?".into(), crate::report::human);
            faults.push(format!(
                "{name} (p{n}) is {} in this plan, {} in the dump{}",
                human(size),
                human(want),
                if is_p8 {
                    " (only --fit-largest or --fit changes it)"
                } else {
                    ""
                }
            ));
        }
    }
    let extra: Vec<String> = d
        .parts
        .iter()
        .filter(|p| !(1..=8).contains(&p.number))
        .map(|p| format!("{} (partition {})", p.name, p.number))
        .collect();
    if !extra.is_empty() {
        faults.push(format!(
            "partitions besides the installer's eight: {}",
            extra.join(", ")
        ));
    }
    faults
}

/// The disks among DISKS (kernel name, partition table) that aren't one of
/// TARGETS and carry one of `ZimaOS`'s fixed PARTUUIDs, each with the
/// partitions that do.
pub fn duplicate_disks(
    disks: &[(String, Option<&crate::parttable::Table>)],
    targets: &[String],
) -> Vec<(String, Vec<String>)> {
    // autorewritten
    let mut duplicates = Vec::new();
    for (name, table) in disks {
        let Some(crate::parttable::Table::Gpt { gpt, .. }) = table else {
            continue;
        };
        if targets.contains(name) {
            continue;
        }
        let hits: Vec<String> = gpt
            .parts
            .iter()
            .map(|p| (p.number, p.uuid.to_ascii_lowercase()))
            .filter(|(_, uuid)| GUIDS.contains(&uuid.as_str()))
            .map(|(number, uuid)| format!("partition {number} ({uuid})"))
            .collect();
        if !hits.is_empty() {
            duplicates.push((name.clone(), hits));
        }
    }
    duplicates
}

/// The plan's problems about this machine (load/plan.rs `check`): on a
/// `ZimaOS` layout, every disk here other than the targets that carries
/// one of the fixed PARTUUIDs.  The restored system's init (`get_device`)
/// needs exactly one blkid match for `root=PARTUUID=`, and drops to
/// sulogin otherwise; so do two disks of mnt-boot.mount's FAT label.
pub fn host_problems(
    layout: &Layout,
    system: &super::target::System,
    mapping: &super::target::Mapping,
) -> Vec<String> {
    // autorewritten
    if of(&layout.v).is_none() {
        return Vec::new();
    }
    let targets: Vec<String> = mapping.pairs.iter().map(|(_, t)| t.clone()).collect();
    let disks: Vec<_> = system
        .disks
        .iter()
        .map(|d| (d.b.name.clone(), d.table.as_ref()))
        .collect();
    duplicate_disks(&disks, &targets)
        .into_iter()
        .map(|(name, hits)| {
            let disk = system
                .disk(&name)
                .map_or_else(|| format!("/dev/{name}"), super::target::TargetDisk::describe);
            let hits = hits.join(", ");
            format!(
                "ZimaOS: {disk} isn't a target, and it carries ZimaOS's fixed PARTUUIDs too ({hits}): the restored system's init needs root=PARTUUID on exactly one disk, and drops to sulogin with two; detach that disk (or erase it) before the restore and before the restored system's first boot"
            )
        })
        .collect()
}

impl Builder<'_> {
    /// p7 (live) and p8 at the backup's tree, which no fstab line mounts.
    pub(crate) fn zimaos_mounts(&mut self, z: &Value) -> Vec<(String, Cmd)> {
        // autorewritten
        let mut out = Vec::new();
        for (i, at) in tree(z) {
            let what = format!("p{} ({})", i + 1, NAMES[i]);
            let Some(p) = part(z, i) else {
                continue; // zimaos_problems says so
            };
            let fstype = s(p, "fstype").filter(|ty| !ty.is_empty());
            let (Some(src), Some(ty)) = (s(p, "device"), fstype) else {
                self.problems.push(format!(
                    "ZimaOS: the dump doesn't say which device or filesystem {what} is"
                ));
                continue;
            };
            let Some(node) = self.names.dev(&src) else {
                self.problems
                    .push(format!("ZimaOS: {what} is {src}, which isn't restored"));
                continue;
            };
            let dir = format!("{}{at}", self.opts.target);
            let mount = Cmd::new(&["mount", "-t", &ty, "-o", "defaults", &node, &dir]).why(
                format!("ZimaOS: {what}, at {at} in the backup's tree, where ZimaOS mounts it"),
            );
            out.push((at.to_string(), mount));
        }
        out
    }

    /// The restore's globs on `ZimaOS`, live (p7 as files): `work_etc`
    /// restored empty (the /etc overlay's work directory, overlayfs's
    /// scratch, which it wants empty at mount), the directory itself kept.
    pub(crate) fn zimaos_restore_globs(&self) -> Vec<String> {
        if of(&self.layout.v).is_some_and(live) {
            vec![format!("!{OVERLAY_AT}/{WORK}/**")]
        } else {
            Vec::new()
        }
    }

    /// What load doesn't restore on `ZimaOS` (plan problems), and what the
    /// plan should say (notes).
    fn zimaos_problems(&mut self, z: &Value) {
        // autorewritten
        for r in strs(z.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {r}"));
        }
        if self.opts.new_uuids {
            self.problems.push("ZimaOS with --new-uuids isn't restored: its partitions' PARTUUIDs are the installer's fixed ones, which GRUB.CFG (root=PARTUUID=), init and RAUC find the slots by, and p1 and the raw slots come back byte for byte".into());
        }
        if !self.layout.uefi() {
            self.problems.push(
                "ZimaOS: the dump says the source didn't boot by UEFI, and ZimaOS boots by UEFI only (GRUB's EFI/BOOT/BOOTX64.EFI on p1)".into(),
            );
        }
        self.problems.extend(record_faults(z));
        self.problems.extend(capture_faults(&self.layout.v, z));
        self.problems.extend(tree_faults(z));
        self.problems.extend(gate_fault(z));
        self.problems.extend(self.zimaos_table_problem(z));
        self.zimaos_notes(z);
    }

    /// The plan's table held to the dump's: only p8's size may change.
    fn zimaos_table_problem(&self, z: &Value) -> Option<String> {
        // autorewritten
        let Some(d) = disk_of(self.layout, z) else {
            return Some("ZimaOS: the plan has no disk holding the dump's p1 (casaos-boot)".into());
        };
        let faults = table_faults(z, d, self.opts.fit_by(&d.name).is_some());
        (!faults.is_empty()).then(|| {
            format!(
                "ZimaOS: the plan's table of {} isn't the installer's as the dump has it (only casaos-data, p8, may change size, and only under --fit-largest or --fit): {}",
                d.name,
                faults.join("; ")
            )
        })
    }

    /// What the plan should say of a `ZimaOS` restore (notes).
    fn zimaos_notes(&mut self, z: &Value) {
        // autorewritten
        if !is_true(z, &["boot", "fallback"]) {
            self.notes.push(format!("ZimaOS: p1 had no {FALLBACK} when the dump was made, so no NVRAM entry is made for it (it is restored as it was)"));
        }
        if self.opts.no_nvram || self.opts.removable {
            self.notes.push(format!("ZimaOS: no NVRAM entry is made (--no-nvram or --removable): the restored disk boots by p1's {FALLBACK}, the removable path, where the firmware looks for one; nothing is written to p1, which is restored byte for byte"));
        }
        if live(z) {
            self.notes.push(format!("ZimaOS: p7 (casaos-overlay) is restored as files, so its inode numbers are new: zimaos-etc-overlay's {ETC_STATE} record names the old upper_etc's, and the first restored boot adopts the upper as a legacy generation and builds /etc once more (docs/design/zimaos.md, decision 1; a dump --disk takes p7 raw)"));
        }
        self.notes.push("ZimaOS: boot the restored disk with the source's disk detached: both carry the installer's fixed PARTUUIDs, and ZimaOS's init drops to sulogin when it finds two".into());
    }

    /// The boot stage on `ZimaOS` (docs/design/zimaos.md, plan item 5).
    pub(crate) fn zimaos_boot(&mut self, z: &Value) -> Vec<Cmd> {
        // autorewritten
        self.zimaos_problems(z);
        let t = self.opts.target.clone();
        let gate = format!(
            "refuses to start unless {t}/{} is there: the restored {}",
            marker(&self.layout.v),
            if live(z) {
                "p7 (the /etc overlay's upper)"
            } else {
                "p8 (casaos-data)"
            }
        );
        let what = "ZimaOS: p1 (GRUB, GRUB.CFG, grubenv), the slots and the boot state are restored byte for byte, p7 and p8 as files; no grub-install, no initramfs, no chroot (there is no root to chroot into: / is a slot's squashfs): every PARTUUID, the FAT serial and grubenv's MACHINE_ID are kept, so the restored system boots its slot as the source did, with no first boot";
        self.notes.push(what.into());
        let mut out = vec![
            Cmd::note(gate),
            Cmd::new(&["sh", "-c", &self.atimes(&t, "if-missing")]).why("the restored atimes (the restore stage lists them), to put back after this stage's reads"),
            Cmd::note(what),
        ];
        let target = disk_of(self.layout, z).and_then(|d| self.names.mapping.target_of(&d.name));
        let Some(target) = target else {
            self.problems
                .push("ZimaOS: ZimaOS's disk has no target".into());
            return out;
        };
        let tdev = format!("/dev/{target}");
        let nvram = self.zimaos_makes_nvram(z);
        out.push(self.zimaos_check_cmd(z, &tdev, nvram));
        if nvram {
            out.extend(nvram_entry(&tdev));
        }
        out.push(
            log_copy(&format!("{t}{DATA_AT}"), &format!("{t}/{LOG}"))
                .why(format!("this restore's log, on the restored p8 (ZimaOS's /DATA/{LOG_DIR}), never in p7's {UPPER}")),
        );
        out.extend(self.boot_tail(&t));
        out
    }

    /// `bko-holt zimaos-check` of the target disk TDEV, NVRAM saying whether
    /// the stage makes the NVRAM entry after it.  Not `warns`, nor
    /// `|| true`: a mismatch fails the boot stage here, before that entry,
    /// also on a `--through` run that took the restore as done by its marker
    /// though a raw write had failed.
    fn zimaos_check_cmd(&self, z: &Value, tdev: &str, nvram: bool) -> Cmd {
        // autorewritten
        let exe = super::zfs_be::self_exe();
        let mut argv = vec![exe.as_str(), "zimaos-check", &self.opts.layout, tdev];
        if nvram {
            argv.push("--nvram");
        }
        let n_raw = raw_n(z);
        let reads: u64 = raw_wants(&self.layout.v)
            .iter()
            .filter(|(i, ..)| *i < n_raw)
            .filter_map(|(_, size, _)| *size)
            .sum();
        let reads = about(reads);
        let by_hand = if nvram {
            " (then with the NVRAM entry's command, to run by hand)"
        } else {
            ""
        };
        Cmd::new(&argv).why(format!("the target's own GPT has the installer's eight as the dump has them; every raw partition (p1-p{n_raw}) is the dump's byte for byte (its SHA-256: it reads about {reads}), so the restore stage's raw writes all finished; and the restored p1 (read, not mounted) has the dump's {GRUBENV} keys (the slots' state, MACHINE_ID), {GRUB_CFG} (its root=PARTUUIDs the restored slots'), FAT serial and label. Any mismatch stops this stage before the NVRAM entry; where a raw partition isn't the dump's, it says what to do if this restore broke off and what to do if the restored ZimaOS has booted since{by_hand}"))
    }

    /// Whether the boot stage makes `ZimaOS`'s NVRAM entry (`nvram_entry`):
    /// not `--no-nvram` nor `--removable`, a UEFI layout, and the dump saw
    /// p1's `BOOTX64.EFI` (`boot.fallback`).
    fn zimaos_makes_nvram(&self, z: &Value) -> bool {
        !self.opts.no_nvram
            && !self.opts.removable
            && self.layout.uefi()
            && is_true(z, &["boot", "fallback"])
    }
}

/// Where the dump's own record of the eight isn't the installer's: one
/// missing, or under another name or PARTUUID.
fn record_faults(z: &Value) -> Vec<String> {
    // autorewritten
    let mut out = Vec::new();
    for (i, (name, guid)) in NAMES.into_iter().zip(GUIDS).enumerate() {
        let n = i + 1;
        let Some(p) = part(z, i) else {
            out.push(format!("ZimaOS: the dump has no partition {n} ({name})"));
            continue;
        };
        let has_guid = s(p, "partuuid").is_some_and(|u| u.eq_ignore_ascii_case(guid));
        if !has_guid || s(p, "partlabel").as_deref() != Some(name) {
            out.push(format!(
                "ZimaOS: the dump's partition {n} isn't the installer's {name} ({guid})"
            ));
        }
    }
    out
}

/// Where the dump took one of the eight the wrong way: p1-p6 (p7 too
/// offline) go raw, the tree's as files.
fn capture_faults(layout: &Value, z: &Value) -> Vec<String> {
    // autorewritten
    let raws: Vec<String> = crate::rawpart::of_layout(layout)
        .into_iter()
        .map(|(dev, _, _)| dev)
        .collect();
    let dump = if live(z) { "live" } else { "dump --disk" };
    let mut out = Vec::new();
    for (i, name) in NAMES.into_iter().enumerate() {
        let Some(dev) = part(z, i).and_then(|p| s(p, "device")) else {
            continue;
        };
        let wants_raw = i < raw_n(z);
        if raws.contains(&dev) == wants_raw {
            continue;
        }
        let (is, takes_it) = if wants_raw {
            ("not a raw partition", "raw (byte for byte)")
        } else {
            ("a raw partition", "as files")
        };
        out.push(format!(
            "ZimaOS: {dev} ({name}) is {is} in the dump, and a {dump} dump takes it {takes_it}"
        ));
    }
    out
}

/// Why the tree's filesystems can't be made again as they were: not ext4,
/// or of no known UUID.
fn tree_faults(z: &Value) -> Vec<String> {
    // autorewritten
    let mut out = Vec::new();
    for (i, _) in tree(z) {
        let Some(p) = part(z, i) else { continue };
        let name = NAMES[i];
        let fstype = s(p, "fstype").unwrap_or_else(|| "nothing known".into());
        if fstype != "ext4" {
            out.push(format!("ZimaOS: {name} holds {fstype}, not ext4"));
        }
        if s(p, "fs_uuid").is_none_or(|u| u.is_empty()) {
            out.push(format!(
                "ZimaOS: the dump has no filesystem UUID of {name}, which is made again with it"
            ));
        }
    }
    out
}

/// Why the boot stage's gate would never open, however complete the restore:
/// the dump didn't see its file (`marker`).  Offline the dump read p8 for it
/// (boot.zimaos.data), as GNOME OS's records `restored_marker_present`.
fn gate_fault(z: &Value) -> Option<String> {
    // autorewritten
    if live(z) {
        (!is_true(z, &["overlay", "upper_etc"])).then(|| format!("ZimaOS: the dump didn't see p7's {UPPER} (the /etc overlay's upper), which the boot stage's gate takes to mean the restore is done: a layout bko-holt hasn't seen"))
    } else if is_true(z, &["data", "log"]) {
        None
    } else if is_true(z, &["data", "read"]) {
        Some(format!(
            "ZimaOS: the dump saw no {DATA_LOG} on p8 (casaos-data; ZimaOS's /var/log, made on its first boot), which the boot stage's gate takes to mean the restore is done ({MARKER_OFFLINE}): ZimaOS never booted from this disk; boot it once, and dump again"
        ))
    } else {
        Some(format!(
            "ZimaOS: the dump couldn't read p8 (casaos-data) for its {DATA_LOG}, which the boot stage's gate takes to mean the restore is done ({MARKER_OFFLINE}): dump again with p8 readable"
        ))
    }
}

/// The NVRAM entry legacy-installer's `register_uefi_boot_entry` makes
/// (`efibootmgr -c -d DISK -p 1 -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI'`,
/// which puts it first in BootOrder), the old "ZimaOS" ones and those
/// for this partition and loader deleted first.
fn nvram_entry(tdev: &str) -> [Cmd; 2] {
    // autorewritten
    let mut dedupe = efi_dedupe(tdev, 1, NVRAM_LOADER);
    dedupe
        .argv
        .extend(["--label".to_string(), NVRAM_LABEL.to_string()]);
    [
        dedupe.why(format!("NVRAM's entries for p1 and {NVRAM_LOADER}, and those labelled \"{NVRAM_LABEL}\" (an earlier install's or restore's), deleted, as ZimaOS's bootstrap deletes them before it makes its own")),
        Cmd::new(&[
            "efibootmgr", "--quiet", "--create", "--disk", tdev, "--part", "1",
            "--label", NVRAM_LABEL, "--loader", NVRAM_LOADER,
        ])
        .why("ZimaOS: the NVRAM entry legacy-installer's register_uefi_boot_entry makes, first in BootOrder"),
    ]
}

// --- zimaos-check ------------------------------------------------------------

/// BYTES in words: "about N GiB" (tenths under 10 GiB), MiB under a tenth
/// of a GiB.
pub fn about(bytes: u64) -> String {
    const GIB: u64 = 1 << 30;
    let tenths = bytes.saturating_mul(10).saturating_add(GIB / 2) / GIB;
    if tenths == 0 {
        format!("about {} MiB", (bytes.saturating_add(1 << 19) >> 20).max(1))
    } else if tenths >= 100 {
        format!("about {} GiB", (tenths + 5) / 10)
    } else {
        format!("about {}.{} GiB", tenths / 10, tenths % 10)
    }
}

/// What `check_in` knows besides the dump and the disk.
#[derive(Debug, Default, Clone)]
pub struct Context {
    /// The target disk's node, for the NVRAM entry's command.
    pub disk: String,
    /// The boot stage makes `ZimaOS`'s NVRAM entry (`zimaos-check
    /// --nvram`): a mismatch's remedy for a restored system that has booted
    /// since gives its command, to run by hand.
    pub nvram: bool,
    /// A line on stderr before each raw partition's SHA-256 (for the boot
    /// stage's log).
    pub progress: bool,
}

/// What the check found.
#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    pub errors: Vec<String>,
    pub summary: String,
    /// Where a raw partition isn't the dump's (or p1's files aren't): what
    /// to do, both ways (`remedy`).
    pub remedy: Option<String>,
}

/// SHA-256 of LEN bytes of SRC at START, read 4 MiB at a time; None where
/// they can't all be read.
fn sha256_at(src: &dyn ByteSource, start: u64, len: u64) -> Option<String> {
    let mut h = crate::bytes::Sha256::new();
    let mut at = 0u64;
    while at < len {
        let n = (len - at).min(4 << 20);
        let b = src.read_exact_at(start.checked_add(at)?, usize::try_from(n).ok()?)?;
        h.update(&b);
        at += n;
    }
    Some(h.hex())
}

/// The check of a restored `ZimaOS` disk (`bko-holt zimaos-check`): SRC is
/// the target disk, SS its logical sector size (the target's own, not the
/// dump's), LAYOUT the dump (its boot.zimaos and raw partitions).  The
/// disk's own GPT has the installer's eight by number, name, type and fixed
/// PARTUUID and nothing else, each starting where the dump has it, p1-p7
/// of its size (p8's is the plan's: `--fit-largest` may change it); every
/// raw partition (p1-p6, p7 too offline) is the dump's image byte for byte
/// (its SHA-256: the restore stage's raw writes all finished, whatever its
/// restored marker says); p1, read with `crate::fatfs` (never mounted), has
/// the dump's FAT serial and label, the grubenv keys GRUB.CFG reads and
/// saves with the dump's values, a GRUB.CFG of the dump's SHA-256 whose
/// `root=PARTUUID`s are the dump's (each one a partition of the restored
/// GPT), and the loader where the dump saw it.
pub fn check(layout: &Value, src: &dyn ByteSource, ss: u64) -> Checked {
    check_in(layout, src, ss, &Context::default())
}

/// What to do about the raw partitions in DIFFER (their names) that
/// aren't the dump's: the check can't tell a restore that broke off (or was
/// never booted) from a restored system that has booted since and wrote
/// them itself, so both remedies, each under its condition; with the NVRAM
/// entry's command (on CX's disk) where the boot stage makes one.
fn remedy(differ: &[String], n_raw: usize, cx: &Context) -> String {
    let (list, verb) = match differ {
        [one] => (one.clone(), "isn't"),
        [init @ .., last] => (format!("{} and {last}", init.join(", ")), "aren't"),
        [] => ("disk".into(), "isn't"),
    };
    let nvram = if cx.nvram {
        let disk = if cx.disk.is_empty() {
            "DISK"
        } else {
            cx.disk.as_str()
        };
        format!(
            "; make ZimaOS's NVRAM entry by hand, which this stage would have made: efibootmgr --create --disk {disk} --part 1 --label {NVRAM_LABEL} --loader '{NVRAM_LOADER}' (first delete the old \"{NVRAM_LABEL}\" entries efibootmgr lists, each with efibootmgr -b NNNN -B)"
        )
    } else {
        String::new()
    };
    format!(
        "the restored {list} {verb} the dump's (said above). If this restore broke off or the restored ZimaOS was never booted: run the restore stage again (load --only restore), then this one. If you have booted the restored ZimaOS since (GRUB and RAUC's mark-good rewrite grubenv on p1, and p7 changes on every boot), the differences are its own: don't restore again (it would roll p1-p{n_raw} back to the dump){nvram}"
    )
}

/// `check`, knowing CX (the disk's node, whether the plan makes the NVRAM
/// entry, progress lines): where a raw partition isn't the dump's (or p1's
/// grubenv, GRUB.CFG, FAT serial or label, or loader aren't), `remedy`.
#[allow(clippy::too_many_lines)]
pub fn check_in(layout: &Value, src: &dyn ByteSource, ss: u64, cx: &Context) -> Checked {
    let mut c = Checked::default();
    let Some(z) = of(layout) else {
        c.errors
            .push("the layout has no boot.zimaos (not a ZimaOS dump)".into());
        return c;
    };
    let Some(gpt) = crate::parttable::read_gpt(src, ss) else {
        c.errors.push(format!(
            "the target has no GPT that could be read ({ss}-byte sectors)"
        ));
        return c;
    };
    let mut extents: [Option<(u64, u64)>; 8] = [None; 8];
    for i in 0..8 {
        let n = i as u32 + 1;
        let Some(e) = gpt.parts.iter().find(|p| p.number == n) else {
            c.errors.push(format!(
                "the restored GPT has no partition {n} ({})",
                NAMES[i]
            ));
            continue;
        };
        if e.name != NAMES[i]
            || e.uuid.to_ascii_lowercase() != GUIDS[i]
            || e.type_guid.to_ascii_lowercase() != TYPES[i]
        {
            c.errors.push(format!(
                "the restored GPT's partition {n} is named {:?}, of type {}, PARTUUID {}: the installer's is {}, {}, {}",
                e.name,
                e.type_guid.to_ascii_lowercase(),
                e.uuid.to_ascii_lowercase(),
                NAMES[i],
                TYPES[i],
                GUIDS[i]
            ));
        }
        let want = |k: &str| part(z, i).and_then(|p| p.get(k)).and_then(Value::as_u64);
        let start = e.first_lba.checked_mul(ss);
        let size = e
            .last_lba
            .checked_sub(e.first_lba)
            .and_then(|x| x.checked_add(1))
            .and_then(|x| x.checked_mul(ss));
        if start.is_none() || start != want("start_bytes") {
            c.errors.push(format!(
                "the restored {} starts at byte {}, the dump's at {}",
                NAMES[i],
                start.map_or("?".into(), |x| x.to_string()),
                want("start_bytes").map_or("?".into(), |x| x.to_string())
            ));
        }
        if i < 7 && (size.is_none() || size != want("size_bytes")) {
            c.errors.push(format!(
                "the restored {} is {} bytes, the dump's {}",
                NAMES[i],
                size.map_or("?".into(), |x| x.to_string()),
                want("size_bytes").map_or("?".into(), |x| x.to_string())
            ));
        }
        extents[i] = start.zip(size);
    }
    let extra: Vec<String> = gpt
        .parts
        .iter()
        .filter(|p| !(1..=8).contains(&p.number))
        .map(|p| format!("{} ({:?})", p.number, p.name))
        .collect();
    if !extra.is_empty() {
        c.errors.push(format!(
            "the restored GPT has partitions besides the eight: {}",
            extra.join(", ")
        ));
    }
    // The raw partitions, byte for byte: a restore whose raw writes broke
    // off (its marker restored by the archiver before them) stops here.
    let wants = raw_wants(layout);
    let n_raw = raw_n(z);
    let mut differ: Vec<String> = Vec::new();
    for i in 0..n_raw {
        let what = format!("{} (p{})", NAMES[i], i + 1);
        let Some((_, size, sha)) = wants.iter().find(|(k, ..)| *k == i) else {
            c.errors
                .push(format!("the dump has no raw image of {what}"));
            continue;
        };
        let (Some(size), Some(sha)) = (*size, sha.as_deref()) else {
            c.errors.push(format!(
                "the dump gives no size or SHA-256 of {what}'s raw image"
            ));
            continue;
        };
        let Some((start, len)) = extents[i] else {
            continue; // the GPT's fault, said
        };
        if len < size {
            continue; // its size, said
        }
        if cx.progress {
            eprintln!(
                "zimaos-check: reading the restored {what}, {} ({size} bytes), for its SHA-256",
                about(size)
            );
        }
        match sha256_at(src, start, size) {
            None => c.errors.push(format!(
                "the restored {what} can't be read ({size} bytes at byte {start})"
            )),
            Some(got) if !got.eq_ignore_ascii_case(sha) => {
                c.errors.push(format!(
                    "the restored {what} isn't the dump's byte for byte (SHA-256 {got}, the dump's {sha})"
                ));
                differ.push(what);
            }
            Some(_) => {}
        }
    }
    // p1's files, read; a fault in them (p1 is raw: its SHA-256 differs
    // too, unless the dump has none) is p1's for `remedy`.  A GRUB.CFG
    // root=PARTUUID that no partition of the restored GPT has is the
    // GPT's (said after, no remedy: the restore stage doesn't write the
    // table), not p1's (review M-b).
    let before = c.errors.len();
    let gpt_faults = check_p1(&mut c, z, src, &gpt, extents[0], n_raw);
    if c.errors.len() > before && !differ.iter().any(|d| d.ends_with("(p1)")) {
        differ.insert(0, format!("{} (p1)", NAMES[0]));
    }
    c.errors.extend(gpt_faults);
    if !differ.is_empty() {
        c.remedy = Some(remedy(&differ, n_raw, cx));
    }
    c
}

/// The restored p1 at EXTENT of SRC (GPT its table), read with
/// `crate::fatfs` (never mounted): its FAT serial and label, grubenv's
/// keys, GRUB.CFG and its `root=PARTUUID`s, and the loader, held to the
/// dump's (Z); the summary, where they agree.  p1's faults go to C; those
/// of GPT (a GRUB.CFG `root=PARTUUID` none of its partitions has) are
/// returned, for C after p1's are counted.
#[allow(clippy::too_many_lines)]
fn check_p1(
    c: &mut Checked,
    z: &Value,
    src: &dyn ByteSource,
    gpt: &crate::parttable::Gpt,
    extent: Option<(u64, u64)>,
    n_raw: usize,
) -> Vec<String> {
    let mut gpt_faults = Vec::new();
    let Some((start, len)) = extent else {
        return gpt_faults;
    };
    let part1 = crate::bytes::OffsetSource {
        inner: src,
        start,
        len,
    };
    let vol = match crate::fatfs::Volume::open(&part1) {
        Ok(v) => v,
        Err(e) => {
            c.errors.push(format!(
                "the restored p1 isn't a FAT file system this reads: {e}"
            ));
            return gpt_faults;
        }
    };
    let b = z.get("boot").cloned().unwrap_or(Value::Null);
    let bs = |path: &[&str]| b.at(path).and_then(Value::as_str).map(str::to_string);
    for (what, got, want) in [
        ("FAT serial", vol.serial_text(), bs(&["fat_serial"])),
        ("FAT label", vol.dir_label(), bs(&["fat_label"])),
    ] {
        if want.is_some() && got != want {
            c.errors.push(format!(
                "the restored p1's {what} is {}, the dump's {}",
                got.unwrap_or_else(|| "none".into()),
                want.unwrap_or_default()
            ));
        }
    }
    let file = |path: &str, max: u64| match vol.find(path) {
        Ok(Some(e)) if !e.dir => vol.read_file(&e, max).ok(),
        _ => None,
    };
    let mut said_env = String::new();
    match file(GRUBENV, 64 << 10).map(|x| crate::snapcore::parse_grubenv(&x)) {
        None => c.errors.push(format!(
            "the restored p1 has no {GRUBENV} that could be read"
        )),
        Some(env) => {
            let mut kv = Vec::new();
            for k in GRUBENV_KEYS {
                let want = bs(&["grubenv", "vars", k]);
                let got = env.get(k).map(str::to_string);
                if got != want {
                    c.errors.push(format!(
                        "the restored grubenv's {k} is {}, the dump's {}",
                        got.map_or("unset".into(), |g| format!("{g:?}")),
                        want.map_or("unset".into(), |w| format!("{w:?}"))
                    ));
                }
                kv.push(format!("{k}={}", env.get(k).unwrap_or("")));
            }
            said_env = kv.join(" ");
        }
    }
    let want_uuids: Vec<String> = strs(b.at(&["grub_cfg", "partuuids"]));
    match file(GRUB_CFG, 1 << 20) {
        None => c.errors.push(format!(
            "the restored p1 has no {GRUB_CFG} that could be read"
        )),
        Some(cfg) => {
            let sha = crate::bytes::sha256_hex(&cfg);
            if let Some(w) = bs(&["grub_cfg", "sha256"]).filter(|w| *w != sha) {
                c.errors.push(format!(
                    "the restored {GRUB_CFG}'s SHA-256 is {sha}, the dump's {w}"
                ));
            }
            let mut got: Vec<String> =
                crate::zimaos::grub_cfg_entries(&String::from_utf8_lossy(&cfg))
                    .into_iter()
                    .map(|e| e.partuuid)
                    .collect();
            got.sort();
            got.dedup();
            if got != want_uuids {
                c.errors.push(format!(
                    "the restored {GRUB_CFG} boots root=PARTUUID {}, the dump's {}",
                    got.join(", "),
                    want_uuids.join(", ")
                ));
            }
            for u in &got {
                if !gpt.parts.iter().any(|p| p.uuid.eq_ignore_ascii_case(u)) {
                    gpt_faults.push(format!(
                        "the restored {GRUB_CFG} boots root=PARTUUID={u}, which no partition of the restored GPT has"
                    ));
                }
            }
        }
    }
    if b.get("fallback") == Some(&Value::Bool(true))
        && !matches!(vol.find(FALLBACK), Ok(Some(e)) if !e.dir)
    {
        c.errors.push(format!(
            "the restored p1 has no {FALLBACK}, the loader the NVRAM entry boots"
        ));
    }
    c.summary = format!(
        "zimaos: the restored GPT has the installer's eight as the dump has them; p1-p{n_raw} are the dump's byte for byte (SHA-256); p1's grubenv ({said_env}), {GRUB_CFG} (root=PARTUUID {}) and FAT serial are the dump's",
        want_uuids.join(", ")
    );
    gpt_faults
}

/// The logical sector size sysfs under ROOT gives the block device NAME
/// (`ROOT/sys/block/NAME/queue/logical_block_size`).
pub fn sysfs_sector_size(root: &std::path::Path, name: &str) -> Option<u64> {
    std::fs::read_to_string(root.join(format!("sys/block/{name}/queue/logical_block_size")))
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|&n| n >= 512 && n.is_power_of_two())
}

/// An image file's sector size, by where its GPT header is: 512 or 4096
/// bytes in; 512 where neither.
pub fn image_sector_size(src: &dyn ByteSource) -> u64 {
    [512u64, 4096]
        .into_iter()
        .find(|&ss| src.read_at(ss, 8) == b"EFI PART")
        .unwrap_or(512)
}

/// The target DEV's logical sector size: a block device's from sysfs under
/// SYSFS_ROOT (its kernel name, the node's links followed), an image
/// file's by `image_sector_size`.  Never the dump's: the target's GPT is in
/// its own sectors.
fn target_sector_size(
    dev: &std::path::Path,
    src: &dyn ByteSource,
    sysfs_root: &std::path::Path,
) -> Result<u64, String> {
    use std::os::unix::fs::FileTypeExt;
    let meta = std::fs::metadata(dev).map_err(|e| format!("{}: {e}", dev.display()))?;
    if !meta.file_type().is_block_device() {
        return Ok(image_sector_size(src));
    }
    let real = std::fs::canonicalize(dev).map_err(|e| format!("{}: {e}", dev.display()))?;
    let name = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    sysfs_sector_size(sysfs_root, &name).ok_or_else(|| {
        format!(
            "{}: its logical sector size can't be read (/sys/block/{name}/queue/logical_block_size)",
            dev.display()
        )
    })
}

/// `bko-holt zimaos-check LAYOUT DEVICE [--nvram]` (not in the usage: run
/// by load's boot stage on `ZimaOS`): `check_in` of the target disk DEVICE
/// against LAYOUT, in DEVICE's own logical sector size, a line on stderr
/// for each raw partition it reads (for the boot stage's log).  `--nvram`:
/// the boot stage makes `ZimaOS`'s NVRAM entry, so a mismatch's remedy
/// gives its command.  DEVICE is read past its page cache
/// (`FileSource::open_direct`); where it can't be, that is exit 3, not a
/// check of what may be stale.  Reads and writes nothing but its report.  Exit 0
/// when all agree, 1 on a mismatch (each said, then what to do), 2 on bad
/// usage, 3 when the layout or the disk can't be read; anything but 0
/// fails the boot stage.
pub fn main(args: &[String]) -> u8 {
    main_with(args, std::path::Path::new("/"))
}

/// `main`, sysfs read under `SYSFS_ROOT`.
pub fn main_with(args: &[String], sysfs_root: &std::path::Path) -> u8 {
    let (layout, dev, nvram) = match args {
        [l, d] => (l, d, false),
        [l, d, f] if f == "--nvram" => (l, d, true),
        _ => {
            eprintln!("usage: bko-holt zimaos-check LAYOUT DEVICE [--nvram]");
            return 2;
        }
    };
    let run = || -> Result<Checked, String> {
        let text =
            crate::bytes::read_to_string_bounded(std::path::Path::new(layout), crate::LAYOUT_MAX)
                .map_err(|e| format!("{layout}: {e}"))?;
        let v = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
        let l = Layout::from_json(v).map_err(|e| format!("{layout}: {e}"))?;
        of(&l.v).ok_or_else(|| format!("{layout}: no boot.zimaos (not a ZimaOS dump)"))?;
        let path = std::path::Path::new(dev);
        // Past the disk's cache: raw-write wrote (and synced) through the
        // partitions' nodes, and the disk's cache can still hold the zeros
        // the partition stage wrote (BackShot1 on g3, 2026-12-14).
        let src = crate::bytes::FileSource::open_direct(path).map_err(|e| format!("{dev}: {e}"))?;
        let ss = target_sector_size(path, &src, sysfs_root)?;
        let cx = Context {
            disk: dev.clone(),
            nvram,
            progress: true,
        };
        Ok(check_in(&l.v, &src, ss, &cx))
    };
    match run() {
        Ok(c) if c.errors.is_empty() => {
            println!("{}", c.summary);
            0
        }
        Ok(c) => {
            for e in &c.errors {
                eprintln!("zimaos: {e}");
            }
            eprintln!(
                "zimaos: {} mismatches between the dump, the restored GPT, the raw partitions and the restored p1",
                c.errors.len()
            );
            if let Some(r) = &c.remedy {
                eprintln!("zimaos: {r}");
            }
            1
        }
        Err(e) => {
            eprintln!("bko-holt zimaos-check: {e}");
            3
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpt_of(parts: &[(u32, &str)]) -> crate::parttable::Table {
        crate::parttable::Table::Gpt {
            pmbr: crate::parttable::Mbr {
                disk_signature: 0,
                boot_code: vec![],
                parts: vec![],
                problems: vec![],
            },
            gpt: crate::parttable::Gpt {
                revision: 0x10000,
                header_size: 92,
                my_lba: 1,
                alternate_lba: 0,
                first_usable_lba: 34,
                last_usable_lba: 0,
                disk_guid: String::new(),
                entries_lba: 2,
                entry_count: 128,
                entry_size: 128,
                primary_ok: true,
                backup: crate::parttable::GptBackup::Ok,
                backup_lba: 0,
                parts: parts
                    .iter()
                    .map(|(n, u)| crate::parttable::GptPart {
                        number: *n,
                        type_guid: crate::zimaos::LINUX_FS.into(),
                        uuid: (*u).to_string(),
                        first_lba: 2048,
                        last_lba: 4095,
                        attributes: 0,
                        name: String::new(),
                    })
                    .collect(),
                problems: vec![],
            },
        }
    }

    /// A disk here that isn't a target and carries a fixed PARTUUID (in any
    /// case, at any number) is named; a target, or a disk without one, isn't.
    #[test]
    fn duplicate_disks_named() {
        let other = gpt_of(&[
            (1, "11111111-2222-4333-8444-555555555555"),
            (9, &GUIDS[4].to_ascii_uppercase()),
        ]);
        let clean = gpt_of(&[(1, "11111111-2222-4333-8444-555555555555")]);
        let target = gpt_of(&[(3, GUIDS[2])]);
        let disks = vec![
            ("sda".to_string(), Some(&other)),
            ("sdb".to_string(), Some(&clean)),
            ("vdb".to_string(), Some(&target)),
            ("sdc".to_string(), None),
        ];
        let got = duplicate_disks(&disks, &["vdb".to_string()]);
        assert_eq!(
            got,
            [(
                "sda".to_string(),
                vec![format!("partition 9 ({})", GUIDS[4])]
            )]
        );
        assert!(duplicate_disks(&disks[1..], &["vdb".into()]).is_empty());
    }

    /// The supported-OS row: 1.8.x only.
    #[test]
    fn supported_is_1_8_only() {
        use crate::osrel::{check_supported, parse};
        let os = |v: &str| {
            parse(&format!(
                "NAME=ZimaOS\nID=zimaos\nVERSION_ID={v}\nPRETTY_NAME=\"ZimaOS {v}\"\n"
            ))
        };
        for v in ["1.8.1", "1.8", "1.8.0", "1.8.9"] {
            assert!(check_supported(Some(&os(v))).is_ok(), "{v}");
        }
        for v in ["1.7.3", "1.9.0", "2.8.1", "1.80", "1", ""] {
            let e = check_supported(Some(&os(v))).unwrap_err();
            assert!(
                e.contains("ZimaOS 1.8 (1.8.x) only") || e.contains("supports only"),
                "{v}: {e}"
            );
        }
        assert!(crate::osrel::supported_names().contains("ZimaOS 1.8"));
    }

    #[test]
    fn about_in_words() {
        for (b, w) in [
            (0, "about 1 MiB"),
            (16 << 20, "about 16 MiB"),
            (100 << 20, "about 0.1 GiB"),
            (3 << 30, "about 3.0 GiB"),
            ((12 << 30) + (400 << 20), "about 12 GiB"),
            (u64::MAX, "about 1717986918 GiB"),
        ] {
            assert_eq!(about(b), w, "{b}");
        }
    }

    #[test]
    fn marker_by_liveness() {
        let l = crate::json::parse(r#"{"boot": {"zimaos": {"live": true}}}"#).unwrap();
        let o = crate::json::parse(r#"{"boot": {"zimaos": {"live": false}}}"#).unwrap();
        assert_eq!(crate::other::restored_marker(&l), MARKER_LIVE);
        assert_eq!(crate::other::restored_marker(&o), MARKER_OFFLINE);
    }
}
