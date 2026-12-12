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
//!   the raw partitions' size (a line on stderr for each).  Where the
//!   restored system has booted since (this restore's log on p8 has a check
//!   that passed for this dump, and no restore stage began since; or
//!   grubenv differs from the dump's only in A_TRY, A_OK, B_TRY, B_OK), its
//!   mismatches say so instead of sending the user back to the restore
//!   stage (which would roll p1/p7 back), with the NVRAM entry's
//!   `efibootmgr` command to run by hand; the stage still stops there.
//! - **Refused**: `--new-uuids`; a dump that refused the system; a plan
//!   whose table isn't the installer's as the dump has it; another disk
//!   whose files aren't in the backup; and, at plan time (`host_problems`),
//!   any disk on this machine other than the targets carrying one of the
//!   fixed PARTUUIDs: `ZimaOS`'s init needs exactly one (sulogin otherwise).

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
        .filter(|v| v.as_object().is_some())
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// Whether the dump was made on the running system (p7 as files there).
pub fn live(z: &Value) -> bool {
    z.get("live") == Some(&Value::Bool(true))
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
    let n = i as u64 + 1;
    z.get("partitions")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("number").and_then(Value::as_u64) == Some(n))
}

/// The partition `--fit-largest` and `--fit` change on source disk DISK of
/// a `ZimaOS` layout V: casaos-data (p8), by its kernel name, whatever the
/// raw partitions' sizes (decision 4: p1-p7 come back byte for byte and
/// exactly so big); None on any other layout, or any other disk
/// (`crate::load::fit`'s `largest` and its fit go by it).
pub fn fit_partition(v: &Value, disk: &str) -> Option<String> {
    let dev = part(of(v)?, 7).and_then(|p| s(p, "device"))?;
    v.at(&["storage", "disks"])?
        .as_array()?
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(disk))?
        .get("partitions")?
        .as_array()?
        .iter()
        .any(|p| p.get("name").and_then(Value::as_str) == Some(dev.as_str()))
        .then_some(dev)
}

/// The tree's mounts: (index, where), p7 only live.
fn tree(z: &Value) -> Vec<(usize, &'static str)> {
    if live(z) {
        vec![(6, OVERLAY_AT), (7, DATA_AT)]
    } else {
        vec![(7, DATA_AT)]
    }
}

/// The dump's partition table of the layout's disk holding p1, checked
/// against the installer's and the dump's own record (boot.zimaos):
/// GPT, the eight and nothing else, each by name, type and fixed PARTUUID,
/// every start the dump's, p1-p7 its size, p8 too unless FITTED.  Each
/// fault, in words.
pub fn table_faults(z: &Value, d: &super::layout::Disk, fitted: bool) -> Vec<String> {
    use super::layout::TableKind;
    let mut out = Vec::new();
    if d.table.as_ref().map(|t| t.kind) != Some(TableKind::Gpt) {
        out.push(format!("{}'s partition table isn't GPT", d.name));
    }
    let ss = d.sector_size;
    for i in 0..8 {
        let n = i as u32 + 1;
        let Some(p) = d.parts.iter().find(|p| p.number == n) else {
            out.push(format!("{} has no partition {n} ({})", d.name, NAMES[i]));
            continue;
        };
        let lc = |x: &Option<String>| x.as_deref().unwrap_or("").to_ascii_lowercase();
        if p.label.as_deref() != Some(NAMES[i])
            || lc(&p.uuid) != GUIDS[i]
            || p.ptype.to_ascii_lowercase() != TYPES[i]
        {
            out.push(format!(
                "partition {n} ({}) is named {:?}, of type {}, PARTUUID {}: the installer's is {}, {}, {}",
                p.name,
                p.label.as_deref().unwrap_or(""),
                p.ptype.to_ascii_lowercase(),
                lc(&p.uuid),
                NAMES[i],
                TYPES[i],
                GUIDS[i]
            ));
        }
        let Some(dp) = part(z, i) else {
            out.push(format!("boot.zimaos has no partition {n}"));
            continue;
        };
        let want = |k: &str| dp.get(k).and_then(Value::as_u64);
        let (start, size) = (p.start_lba.checked_mul(ss), p.sectors.checked_mul(ss));
        if start.is_none() || start != want("start_bytes") {
            out.push(format!(
                "{} (p{n}) starts at byte {} in this plan, at {} in the dump",
                NAMES[i],
                start.map_or("?".into(), |x| x.to_string()),
                want("start_bytes").map_or("?".into(), |x| x.to_string())
            ));
        }
        if (i < 7 || !fitted) && (size.is_none() || size != want("size_bytes")) {
            out.push(format!(
                "{} (p{n}) is {} in this plan, {} in the dump{}",
                NAMES[i],
                size.map_or("?".into(), crate::report::human),
                want("size_bytes").map_or("?".into(), crate::report::human),
                if i < 7 {
                    ""
                } else {
                    " (only --fit-largest or --fit changes it)"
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
        out.push(format!(
            "partitions besides the installer's eight: {}",
            extra.join(", ")
        ));
    }
    out
}

/// The disks among DISKS (kernel name, partition table) that aren't one of
/// TARGETS and carry one of `ZimaOS`'s fixed PARTUUIDs, each with the
/// partitions that do.
pub fn duplicate_disks(
    disks: &[(String, Option<&crate::parttable::Table>)],
    targets: &[String],
) -> Vec<(String, Vec<String>)> {
    disks
        .iter()
        .filter(|(n, _)| !targets.contains(n))
        .filter_map(|(n, t)| {
            let Some(crate::parttable::Table::Gpt { gpt, .. }) = t else {
                return None;
            };
            let hits: Vec<String> = gpt
                .parts
                .iter()
                .filter(|p| GUIDS.contains(&p.uuid.to_ascii_lowercase().as_str()))
                .map(|p| format!("partition {} ({})", p.number, p.uuid.to_ascii_lowercase()))
                .collect();
            (!hits.is_empty()).then(|| (n.clone(), hits))
        })
        .collect()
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
    if of(&layout.v).is_none() {
        return Vec::new();
    }
    let targets: Vec<String> = mapping.pairs.iter().map(|(_, t)| t.clone()).collect();
    let disks: Vec<(String, Option<&crate::parttable::Table>)> = system
        .disks
        .iter()
        .map(|d| (d.b.name.clone(), d.table.as_ref()))
        .collect();
    duplicate_disks(&disks, &targets)
        .into_iter()
        .map(|(n, hits)| {
            let desc = system
                .disk(&n)
                .map_or_else(|| format!("/dev/{n}"), super::target::TargetDisk::describe);
            format!(
                "ZimaOS: {desc} isn't a target, and it carries ZimaOS's fixed PARTUUIDs too ({}): the restored system's init needs root=PARTUUID on exactly one disk, and drops to sulogin with two; detach that disk (or erase it) before the restore and before the restored system's first boot",
                hits.join(", ")
            )
        })
        .collect()
}

impl Builder<'_> {
    /// The layout's disk holding p1 (by the dump's device name).
    fn zimaos_disk(&self, z: &Value) -> Option<super::layout::Disk> {
        let dev = part(z, 0).and_then(|p| s(p, "device"))?;
        self.layout
            .disks
            .iter()
            .find(|d| d.parts.iter().any(|p| p.name == dev))
            .cloned()
    }

    /// p7 (live) and p8 at the backup's tree, which no fstab line mounts.
    pub(crate) fn zimaos_mounts(&mut self, z: &Value) -> Vec<(String, Cmd)> {
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for (i, at) in tree(z) {
            let what = format!("p{} ({})", i + 1, NAMES[i]);
            let Some(x) = part(z, i) else {
                continue; // zimaos_problems says so
            };
            let (Some(src), Some(ty)) = (s(x, "device"), s(x, "fstype").filter(|y| !y.is_empty()))
            else {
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
            out.push((
                at.to_string(),
                Cmd::new(&[
                    "mount",
                    "-t",
                    &ty,
                    "-o",
                    "defaults",
                    &node,
                    &format!("{t}{at}"),
                ])
                .why(format!(
                    "ZimaOS: {what}, at {at} in the backup's tree, where ZimaOS mounts it"
                )),
            ));
        }
        out
    }

    /// The restore's globs on `ZimaOS`, live (p7 as files): `work_etc`
    /// restored empty (the /etc overlay's work directory, overlayfs's
    /// scratch, which it wants empty at mount), the directory itself kept.
    pub(crate) fn zimaos_restore_globs(&self) -> Vec<String> {
        match of(&self.layout.v) {
            Some(z) if live(z) => vec![format!("!{OVERLAY_AT}/{WORK}/**")],
            _ => Vec::new(),
        }
    }

    /// What load doesn't restore on `ZimaOS` (plan problems), and what the
    /// plan should say (notes).
    fn zimaos_problems(&mut self, z: &Value) {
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
        let live = live(z);
        for i in 0..8 {
            let Some(p) = part(z, i) else {
                self.problems.push(format!(
                    "ZimaOS: the dump has no partition {} ({})",
                    i + 1,
                    NAMES[i]
                ));
                continue;
            };
            if s(p, "partuuid").map(|u| u.to_ascii_lowercase()).as_deref() != Some(GUIDS[i])
                || s(p, "partlabel").as_deref() != Some(NAMES[i])
            {
                self.problems.push(format!(
                    "ZimaOS: the dump's partition {} isn't the installer's {} ({})",
                    i + 1,
                    NAMES[i],
                    GUIDS[i]
                ));
            }
        }
        // The raw ones: p1-p6 (p7 too offline) raw, the tree's not.
        let raws: Vec<String> = crate::rawpart::of_layout(&self.layout.v)
            .into_iter()
            .map(|(n, _, _)| n)
            .collect();
        for i in 0..8 {
            let Some(dev) = part(z, i).and_then(|p| s(p, "device")) else {
                continue;
            };
            let want = i < raw_n(z);
            if raws.contains(&dev) != want {
                self.problems.push(format!(
                    "ZimaOS: {dev} ({}) is {} in the dump, and a {} dump takes it {}",
                    NAMES[i],
                    if want {
                        "not a raw partition"
                    } else {
                        "a raw partition"
                    },
                    if live { "live" } else { "dump --disk" },
                    if want {
                        "raw (byte for byte)"
                    } else {
                        "as files"
                    }
                ));
            }
        }
        for (i, _) in tree(z) {
            let Some(p) = part(z, i) else { continue };
            if s(p, "fstype").as_deref() != Some("ext4") {
                self.problems.push(format!(
                    "ZimaOS: {} holds {}, not ext4",
                    NAMES[i],
                    s(p, "fstype").unwrap_or_else(|| "nothing known".into())
                ));
            }
            if s(p, "fs_uuid").is_none_or(|u| u.is_empty()) {
                self.problems.push(format!(
                    "ZimaOS: the dump has no filesystem UUID of {}, which is made again with it",
                    NAMES[i]
                ));
            }
        }
        // The gate's file (`marker`).
        if live {
            if z.at(&["overlay", "upper_etc"]) != Some(&Value::Bool(true)) {
                self.problems.push(format!("ZimaOS: the dump didn't see p7's {UPPER} (the /etc overlay's upper), which the boot stage's gate takes to mean the restore is done: a layout bko-holt hasn't seen"));
            }
        } else if z.at(&["data", "log"]) != Some(&Value::Bool(true)) {
            // The dump read p8 for it (boot.zimaos.data), as GNOME OS's
            // records restored_marker_present: without it the gate would
            // never open, however complete the restore.
            let read = z.at(&["data", "read"]) == Some(&Value::Bool(true));
            self.problems.push(if read {
                format!("ZimaOS: the dump saw no {DATA_LOG} on p8 (casaos-data; ZimaOS's /var/log, made on its first boot), which the boot stage's gate takes to mean the restore is done ({MARKER_OFFLINE}): ZimaOS never booted from this disk; boot it once, and dump again")
            } else {
                format!("ZimaOS: the dump couldn't read p8 (casaos-data) for its {DATA_LOG}, which the boot stage's gate takes to mean the restore is done ({MARKER_OFFLINE}): dump again with p8 readable")
            });
        }
        // The table: as the dump has it; only p8's size may change.
        match self.zimaos_disk(z) {
            None => self
                .problems
                .push("ZimaOS: the plan has no disk holding the dump's p1 (casaos-boot)".into()),
            Some(d) => {
                let fitted = self.opts.fit_by(&d.name).is_some();
                let faults = table_faults(z, &d, fitted);
                if !faults.is_empty() {
                    self.problems.push(format!(
                        "ZimaOS: the plan's table of {} isn't the installer's as the dump has it (only casaos-data, p8, may change size, and only under --fit-largest or --fit): {}",
                        d.name,
                        faults.join("; ")
                    ));
                }
                let dn = d.name.clone();
                let others: Vec<String> = self
                    .layout
                    .disks
                    .iter()
                    .filter(|o| o.used && o.name != dn)
                    .map(super::layout::Disk::describe)
                    .collect();
                if !others.is_empty() {
                    let names: Vec<&str> = self
                        .layout
                        .disks
                        .iter()
                        .filter(|o| o.used && o.name != dn)
                        .map(|o| o.name.as_str())
                        .collect();
                    self.problems.push(format!("ZimaOS: the dump has {} too, which isn't ZimaOS's disk: its files aren't in the backup (p7, p8 and the raw partitions only), so a restore would erase its target and leave it empty; to leave it out, give load --leave-out-disk {}; or dump again with --only-disk {dn}", others.join("; "), names.join(" --leave-out-disk ")));
                }
            }
        }
        if z.at(&["boot", "fallback"]) != Some(&Value::Bool(true)) {
            self.notes.push(format!("ZimaOS: p1 had no {FALLBACK} when the dump was made, so no NVRAM entry is made for it (it is restored as it was)"));
        }
        if self.opts.no_nvram || self.opts.removable {
            self.notes.push(format!("ZimaOS: no NVRAM entry is made (--no-nvram or --removable): the restored disk boots by p1's {FALLBACK}, the removable path, where the firmware looks for one; nothing is written to p1, which is restored byte for byte"));
        }
        if live {
            self.notes.push(format!("ZimaOS: p7 (casaos-overlay) is restored as files, so its inode numbers are new: zimaos-etc-overlay's {ETC_STATE} record names the old upper_etc's, and the first restored boot adopts the upper as a legacy generation and builds /etc once more (docs/design/zimaos.md, decision 1; a dump --disk takes p7 raw)"));
        }
        self.notes.push("ZimaOS: boot the restored disk with the source's disk detached: both carry the installer's fixed PARTUUIDs, and ZimaOS's init drops to sulogin when it finds two".into());
    }

    /// The boot stage on `ZimaOS` (docs/design/zimaos.md, plan item 5).
    pub(crate) fn zimaos_boot(&mut self, z: &Value) -> Vec<Cmd> {
        self.zimaos_problems(z);
        let t = self.opts.target.clone();
        let mut out = vec![Cmd::note(format!(
            "refuses to start unless {t}/{} is there: the restored {}",
            marker(&self.layout.v),
            if live(z) {
                "p7 (the /etc overlay's upper)"
            } else {
                "p8 (casaos-data)"
            }
        ))];
        out.push(Cmd::new(&["sh", "-c", &self.atimes(&t, "if-missing")]).why("the restored atimes (the restore stage lists them), to put back after this stage's reads"));
        let what = "ZimaOS: p1 (GRUB, GRUB.CFG, grubenv), the slots and the boot state are restored byte for byte, p7 and p8 as files; no grub-install, no initramfs, no chroot (there is no root to chroot into: / is a slot's squashfs): every PARTUUID, the FAT serial and grubenv's MACHINE_ID are kept, so the restored system boots its slot as the source did, with no first boot";
        self.notes.push(what.into());
        out.push(Cmd::note(what));
        let tdev = self
            .zimaos_disk(z)
            .and_then(|d| self.names.mapping.target_of(&d.name))
            .map(|x| format!("/dev/{x}"));
        let Some(tdev) = tdev else {
            self.problems
                .push("ZimaOS: ZimaOS's disk has no target".into());
            return out;
        };
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        // Not `warns`, nor `|| true`: a mismatch fails the boot stage here,
        // before the NVRAM entry, also on a `--through` run that took the
        // restore as done by its marker though a raw write had failed.
        let reads: u64 = raw_wants(&self.layout.v)
            .iter()
            .filter(|(i, ..)| *i < raw_n(z))
            .filter_map(|(_, size, _)| *size)
            .sum();
        out.push(
            Cmd::new(&[exe.as_str(), "zimaos-check", &self.opts.layout, &tdev, &format!("{t}/{LOG}")])
                .why(format!("the target's own GPT has the installer's eight as the dump has them; every raw partition (p1-p{}) is the dump's byte for byte (its SHA-256: it reads about {}, a line on stderr for each partition), so the restore stage's raw writes all finished; and the restored p1 (read, not mounted) has the dump's {GRUBENV} keys (the slots' state, MACHINE_ID), {GRUB_CFG} (its root=PARTUUIDs the restored slots'), FAT serial and label. Any mismatch stops this stage before the NVRAM entry; where this restore's log on p8 ({LOG_DIR}) or grubenv shows the restored system has booted since, it says so instead of sending you back to the restore stage, and gives the NVRAM entry's command", raw_n(z), about(reads))),
        );
        out.extend(self.zimaos_nvram(z, &tdev));
        out.push(
            log_copy(&format!("{t}{DATA_AT}"), &format!("{t}/{LOG}"))
                .why(format!("this restore's log, on the restored p8 (ZimaOS's /DATA/{LOG_DIR}), never in p7's {UPPER}")),
        );
        out.extend(self.boot_tail(&t));
        out
    }

    /// The NVRAM entry legacy-installer's `register_uefi_boot_entry` makes
    /// (`efibootmgr -c -d DISK -p 1 -L ZimaOS -l '\EFI\BOOT\BOOTX64.EFI'`,
    /// which puts it first in BootOrder), the old "ZimaOS" ones and those
    /// for this partition and loader deleted first.
    fn zimaos_nvram(&mut self, z: &Value, tdev: &str) -> Vec<Cmd> {
        if self.opts.no_nvram
            || self.opts.removable
            || !self.layout.uefi()
            || z.at(&["boot", "fallback"]) != Some(&Value::Bool(true))
        {
            return Vec::new();
        }
        let mut dedupe = efi_dedupe(tdev, 1, NVRAM_LOADER);
        dedupe
            .argv
            .extend(["--label".to_string(), NVRAM_LABEL.to_string()]);
        vec![
            dedupe.why(format!("NVRAM's entries for p1 and {NVRAM_LOADER}, and those labelled \"{NVRAM_LABEL}\" (an earlier install's or restore's), deleted, as ZimaOS's bootstrap deletes them before it makes its own")),
            Cmd::new(&[
                "efibootmgr", "--quiet", "--create", "--disk", tdev, "--part", "1",
                "--label", NVRAM_LABEL, "--loader", NVRAM_LOADER,
            ])
            .why("ZimaOS: the NVRAM entry legacy-installer's register_uefi_boot_entry makes, first in BootOrder"),
        ]
    }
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

/// How the summary of a check that passed begins (`Checked::summary`,
/// which the boot stage's log keeps): a later check finds it in the log
/// copied to p8 (`Context::log`), with the dump's `generated` at its end.
pub const PASSED: &str = "zimaos: the restored GPT has the installer's eight as the dump has them";

/// What `check_in` knows besides the dump and the disk.
#[derive(Debug, Default, Clone)]
pub struct Context {
    /// The target disk's node, for the NVRAM entry's command.
    pub disk: String,
    /// This restore's log as the boot stage copied it to p8 (`LOG`'s
    /// load.log), unless a restore stage began in this session after it was
    /// written (`main_with` leaves it out then).
    pub log: Option<String>,
    /// A line on stderr before each raw partition's SHA-256.
    pub progress: bool,
}

/// The grubenv keys GRUB.CFG's `save_env` and RAUC's mark-good write at
/// each boot (TRY counted up by GRUB, OK and TRY set by mark-good).
const BOOT_KEYS: [&str; 4] = ["A_TRY", "A_OK", "B_TRY", "B_OK"];

/// Why the restored system has booted since this restore, if something
/// says so: the log on p8 (CX's) has a check that passed for this dump (its
/// `generated`), so this restore's boot stage finished; or the restored
/// grubenv differs from the dump's in `BOOT_KEYS` only.  (After a boot that
/// RAUC marks good, grubenv's values are often the dump's again: then only
/// the log tells.)
fn booted_since(layout: &Value, src: &dyn ByteSource, ss: u64, cx: &Context) -> Option<String> {
    let mut why = Vec::new();
    let generated = layout
        .get("generated")
        .and_then(Value::as_str)
        .filter(|g| !g.trim().is_empty());
    if let (Some(g), Some(log)) = (generated, cx.log.as_deref()) {
        let end = format!("dump generated {g}");
        if log
            .lines()
            .any(|l| l.starts_with(PASSED) && l.trim_end().ends_with(&end))
        {
            why.push(format!("this restore's boot stage passed this check before: its log on p8 (/DATA/{LOG_DIR}/load.log) says so"));
        }
    }
    let z = of(layout)?;
    let gpt = crate::parttable::read_gpt(src, ss)?;
    let p1 = gpt.parts.iter().find(|p| p.number == 1)?;
    let part = crate::bytes::OffsetSource {
        inner: src,
        start: p1.first_lba.checked_mul(ss)?,
        len: p1
            .last_lba
            .checked_sub(p1.first_lba)?
            .checked_add(1)?
            .checked_mul(ss)?,
    };
    let env = crate::fatfs::Volume::open(&part)
        .ok()
        .and_then(|vol| match vol.find(GRUBENV) {
            Ok(Some(e)) if !e.dir => vol
                .read_file(&e, 64 << 10)
                .ok()
                .map(|b| crate::snapcore::parse_grubenv(&b)),
            _ => None,
        });
    if let Some(env) = env {
        let differ: Vec<String> = GRUBENV_KEYS
            .iter()
            .filter(|k| {
                env.get(k).map(str::to_string)
                    != z.at(&["boot", "grubenv", "vars", k])
                        .and_then(Value::as_str)
                        .map(str::to_string)
            })
            .map(|k| format!("{k}={}", env.get(k).unwrap_or("")))
            .collect();
        if !differ.is_empty()
            && differ
                .iter()
                .all(|d| BOOT_KEYS.iter().any(|k| d.starts_with(&format!("{k}="))))
        {
            why.push(format!("the restored grubenv differs from the dump's only in what GRUB.CFG's save_env and RAUC's mark-good write at each boot ({})", differ.join(" ")));
        }
    }
    (!why.is_empty()).then(|| why.join("; and "))
}

/// What the check found.
#[derive(Debug, Default, PartialEq)]
pub struct Checked {
    pub errors: Vec<String>,
    pub summary: String,
}

/// The dump's raw images of the eight (`crate::rawpart::of_layout`), by
/// fixed PARTUUID: (index, size in bytes, SHA-256).
fn raw_wants(layout: &Value) -> Vec<(usize, Option<u64>, Option<String>)> {
    crate::rawpart::of_layout(layout)
        .into_iter()
        .filter_map(|(_, uuid, r)| {
            let i = GUIDS.iter().position(|g| *g == uuid)?;
            Some((
                i,
                r.get("size_bytes").and_then(Value::as_u64),
                s(&r, "sha256"),
            ))
        })
        .collect()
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

/// `check`, knowing CX: where the restored system has booted since this
/// restore (`booted_since`), what it wrote since (p1's grubenv, p7) is no
/// fault: the mismatches say so instead of sending the user back to the
/// restore stage (which would roll them back), and a last error gives the
/// NVRAM entry's command, to make it by hand.  Still a failure: the boot
/// stage stops before the NVRAM entry either way.
pub fn check_in(layout: &Value, src: &dyn ByteSource, ss: u64, cx: &Context) -> Checked {
    let booted = booted_since(layout, src, ss, cx);
    let mut c = check_body(layout, src, ss, cx, booted.as_deref());
    if let Some(why) = booted.filter(|_| !c.errors.is_empty()) {
        let disk = if cx.disk.is_empty() {
            "DISK"
        } else {
            cx.disk.as_str()
        };
        c.errors.push(format!(
            "the restored system has booted since this restore ({why}): ZimaOS writes p1's grubenv at each boot (GRUB.CFG's save_env, RAUC's mark-good), /etc's overlay (p7) as it runs, and a slot when it updates, so the disk is no longer the dump's, and that is no fault. Don't run the restore stage again (it would roll p1-p{} back to the dump); this stage stops here. To make ZimaOS's NVRAM entry by hand: efibootmgr --create --disk {disk} --part 1 --label {NVRAM_LABEL} --loader '{NVRAM_LOADER}' (first delete the old \"{NVRAM_LABEL}\" entries efibootmgr lists, each with efibootmgr -b NNNN -B)",
            of(layout).map_or(RAW_LIVE, raw_n)
        ));
    }
    c
}

#[allow(clippy::too_many_lines)]
fn check_body(
    layout: &Value,
    src: &dyn ByteSource,
    ss: u64,
    cx: &Context,
    booted: Option<&str>,
) -> Checked {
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
            Some(got) if !got.eq_ignore_ascii_case(sha) => c.errors.push(match booted {
                None => format!(
                    "the restored {what} isn't the dump's byte for byte (SHA-256 {got}, the dump's {sha}): the restore stage's raw write of it didn't finish, or something wrote it since; run the restore stage again (load --only restore), then this one"
                ),
                Some(_) => format!(
                    "the restored {what} isn't the dump's byte for byte (SHA-256 {got}, the dump's {sha}): the restored system has booted since this restore and wrote it (said below)"
                ),
            }),
            Some(_) => {}
        }
    }
    let Some((start, len)) = extents[0] else {
        return c;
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
            return c;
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
                    c.errors.push(format!(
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
        "{PASSED}; p1-p{n_raw} are the dump's byte for byte (SHA-256); p1's grubenv ({said_env}), {GRUB_CFG} (root=PARTUUID {}) and FAT serial are the dump's; dump generated {}",
        want_uuids.join(", "),
        layout
            .get("generated")
            .and_then(Value::as_str)
            .unwrap_or("-")
    );
    c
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

/// `bko-holt zimaos-check LAYOUT DEVICE [LOGDIR]` (not in the usage: run by
/// load's boot stage on `ZimaOS`): `check_in` of the target disk DEVICE
/// against LAYOUT, in DEVICE's own logical sector size, a line on stderr
/// for each raw partition it reads.  LOGDIR is where the boot stage copies
/// this restore's log (p8's `LOG_DIR`): its load.log, if there (not a
/// symbolic link), is `Context::log`, unless this session's restore.started
/// (`RUN_DIR`) is newer, a restore stage begun since.  Reads and writes
/// nothing but its report.  Exit 0 when all agree, 1 on a mismatch (each
/// said), 2 on bad usage, 3 when the layout or the disk can't be read;
/// anything but 0 fails the boot stage.
pub fn main(args: &[String]) -> u8 {
    main_with(args, std::path::Path::new("/"))
}

/// The last `LOG_TAIL` bytes of LOGDIR/load.log, where neither is a
/// symbolic link (the restored tree's own could lead anywhere); None when
/// it isn't there, or a restore stage began after it was written (this
/// session's restore.started under ROOT, newer than it).
pub fn earlier_log(dir: &std::path::Path, root: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const LOG_TAIL: u64 = 8 << 20;
    if !std::fs::symlink_metadata(dir).ok()?.is_dir() {
        return None;
    }
    let file = dir.join("load.log");
    let meta = std::fs::symlink_metadata(&file).ok()?;
    if !meta.is_file() {
        return None;
    }
    let started = root.join(super::status::restore_started_marker().trim_start_matches('/'));
    if let (Ok(m), Ok(log)) = (
        std::fs::metadata(&started).and_then(|m| m.modified()),
        meta.modified(),
    ) {
        if m > log {
            return None;
        }
    }
    let mut f = std::fs::File::open(&file).ok()?;
    f.seek(SeekFrom::Start(meta.len().saturating_sub(LOG_TAIL)))
        .ok()?;
    let mut b = Vec::new();
    f.take(LOG_TAIL).read_to_end(&mut b).ok()?;
    Some(String::from_utf8_lossy(&b).into_owned())
}

/// `main`, sysfs and `RUN_DIR` read under SYSFS_ROOT.
pub fn main_with(args: &[String], sysfs_root: &std::path::Path) -> u8 {
    let (layout, dev, logdir) = match args {
        [l, d] => (l, d, None),
        [l, d, g] => (l, d, Some(g)),
        _ => {
            eprintln!("usage: bko-holt zimaos-check LAYOUT DEVICE [LOGDIR]");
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
        let src = crate::bytes::FileSource::open(path).map_err(|e| format!("{dev}: {e}"))?;
        let ss = target_sector_size(path, &src, sysfs_root)?;
        let cx = Context {
            disk: dev.clone(),
            log: logdir.and_then(|g| earlier_log(std::path::Path::new(g), sysfs_root)),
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
        assert!(
            crate::osrel::supported_names()
                .ends_with(", Puppy Linux TrixiePup64 Wayland 2606 or ZimaOS 1.8")
        );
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
