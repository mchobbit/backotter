//! `load` for Ubuntu Core 24 (docs/design/ubuntu-core.md).  The partition
//! stage makes the pc gadget's table as the dump has it (GPT names, type
//! GUIDs, PARTUUIDs, sizes, attributes: only ubuntu-data may grow, under
//! --fit-largest); format keeps every label and UUID and the seed's vfat
//! volume ID; an encrypted save and data get their kept LUKS2 headers back
//! (commands.rs's `keep_header` arm, `crate::luksheader`).  The mount stage
//! mounts the four partitions at snap-bootstrap's run-mode mount points,
//! the backup's tree: there is no `/` and no fstab.
//!
//! The boot stage regenerates nothing: no grub-install, no update-grub, no
//! initramfs (each kernel's kernel.efi is restored on ubuntu-boot), and no
//! NVRAM entry: shim's fallback in the restored seed makes `ubuntu` on the
//! first boot (U1).  It checks that the restored tree boots (modeenv's
//! kernels and recovery systems are there), writes the gadget's MBR code
//! and BIOS Boot core.img back, and with --new-machine points the seed's
//! grubenv at recover mode (Decision 2b).

use super::commands::{Builder, Cmd, log_copy};
use crate::json::Value;
use crate::snapcore::ROLES;

/// What a restored Ubuntu Core tree has once the restore is done.
pub const MARKER: &str = "run/mnt/data/system-data/var/lib/snapd/modeenv";
/// Where the boot stage's log goes in the restored tree (/var/log).
pub const LOG: &str = "run/mnt/data/system-data/var/log/bko-holt";

/// The layout's boot.snapcore, when the source is Ubuntu Core.
pub fn of(layout: &Value) -> Option<&Value> {
    layout
        .at(&["boot", "snapcore"])
        .filter(|v| v.as_object().is_some())
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// boot.snapcore's partition of ROLE.
pub fn part<'a>(sc: &'a Value, r: &str) -> Option<&'a Value> {
    sc.get("partitions")
        .and_then(Value::as_array)?
        .iter()
        .find(|p| p.get("role").and_then(Value::as_str) == Some(r))
}

/// The recovery system --new-machine boots recover mode of, and why.
///
/// U1 found that recover mode of the image's system (`20240603`, its kernel
/// pc-kernel_1803) asks for the recovery key on a new TPM and unlocks the
/// data, and that of a system made later by snapd 2.78 (`bko-20261114`,
/// pc-kernel_3908) doesn't.  U3 found why (docs/design/ubuntu-core.md,
/// "What U2/U3 found"): recover mode runs the recovery system's own kernel,
/// whose initramfs holds snap-bootstrap.  The newer one (secboot's
/// `ActivateContext`) tries a recovery key only against keyslots its LUKS2
/// tokens type as recovery keyslots, and a header made by the install's
/// older snapd has no tokens: it boots on with ubuntu-data locked.  The
/// install's own system's kernel made those keyslots and opens them.  So
/// the system chosen is the first good one (modeenv's `good_recovery_systems`,
/// in the order snapd made them, with its model on the seed): the one the
/// device was installed from.
pub fn recover_system(sc: &Value) -> Result<(String, String), String> {
    // autorewritten
    let on_seed = sc.arr_at(&["seed", "systems"]);
    let (label, system) = strs(sc.at(&["modeenv", "good_recovery_systems"]))
        .into_iter()
        .find_map(|label| {
            let system = on_seed
                .iter()
                .find(|system| system.get_str("label") == Some(label.as_str()))?;
            (system.get_bool("model") == Some(true)).then_some((label, system))
        })
        .ok_or("Ubuntu Core: --new-machine needs a good recovery system on the seed (modeenv's good_recovery_systems, with its model), and the dump has none")?;
    let kernel = system
        .get_str("kernel")
        .map(|k| format!(" (kernel {})", k.trim_start_matches("/snaps/")))
        .unwrap_or_default();
    let why = format!(
        "{label}, the first good recovery system{kernel}: its kernel's initramfs is the one that made the LUKS2 keyslots, and asks for the recovery key in recover mode on a new TPM (a system made later by a newer snapd boots recover mode with ubuntu-data locked: its snap-bootstrap tries the recovery key only on keyslots with LUKS2 tokens)"
    );
    Ok((label, why))
}

/// The check of a restored tree at T, as a shell script: modeenv says
/// mode=run; each of its `current_kernels` has EFI/ubuntu/K/kernel.efi on
/// ubuntu-boot; EFI/ubuntu/kernel.efi (the run-mode kernel, a symlink
/// since UC20) points at one of them, and the run grubenv's `snap_kernel`,
/// when set, names one; no kernel is being tried; each of
/// `current_recovery_systems` has systems/LABEL/model on ubuntu-seed;
/// modeenv's base and gadget are in system-data/var/lib/snapd/snaps; the
/// model is on ubuntu-boot.  A mismatch fails the stage.  `WANT_KERNELS` and
/// `WANT_SYSTEMS` are the dump's: a restored tree that differs (a backup
/// taken across a refresh) is a warning, since the tree's own files are
/// what boots.
pub fn check_script(t: &str, want_kernels: &str, want_systems: &str) -> String {
    // autorewritten
    let [t, wk, ws] = [t, want_kernels, want_systems].map(super::shell_quote);
    format!(
        r#"t=$(readlink -f {t}) || exit 1; wk={wk}; ws={ws}; errs=; nbad=0
err() {{ errs="${{errs}}snapcore: $*
"; nbad=$((nbad + 1)); }}
seed=$t/run/mnt/ubuntu-seed; boot=$t/run/mnt/ubuntu-boot; data=$t/run/mnt/data
m=$data/system-data/var/lib/snapd/modeenv
[ -f "$m" ] || {{ echo "snapcore: system-data/var/lib/snapd/modeenv isn't on the restored ubuntu-data" >&2; exit 1; }}
v() {{ sed -n "s/^$1=//p" "$m" | tail -n 1; }}
mode=$(v mode); [ "$mode" = run ] || err "modeenv says mode=$mode, not run"
ks=$(v current_kernels | tr , ' '); rs=$(v current_recovery_systems | tr , ' ')
[ -n "$ks" ] || err "modeenv names no current_kernels"
for k in $ks; do [ -f "$boot/EFI/ubuntu/$k/kernel.efi" ] || err "modeenv's kernel $k has no EFI/ubuntu/$k/kernel.efi on the restored ubuntu-boot"; done
l=$(readlink "$boot/EFI/ubuntu/kernel.efi" 2>/dev/null); rk=${{l%%/*}}
if [ -z "$l" ]; then
  err "ubuntu-boot has no EFI/ubuntu/kernel.efi symlink (the run-mode kernel)"
else
  case " $ks " in *" $rk "*) [ -f "$boot/EFI/ubuntu/$l" ] || err "EFI/ubuntu/kernel.efi points at $l, which isn't there" ;; *) err "EFI/ubuntu/kernel.efi points at $l, not at one of modeenv's current_kernels ($ks)" ;; esac
fi
g=$boot/EFI/ubuntu/grubenv
sk=$(sed -n 's/^snap_kernel=//p' "$g" 2>/dev/null | tail -n 1)
[ -z "$sk" ] || case " $ks " in *" $sk "*) ;; *) err "the run grubenv's snap_kernel=$sk isn't one of modeenv's current_kernels ($ks)" ;; esac
st=$(sed -n 's/^kernel_status=//p' "$g" 2>/dev/null | tail -n 1)
[ -z "$st" ] || err "the run grubenv says kernel_status=$st: a kernel refresh was being tried"
[ -n "$rs" ] || err "modeenv names no current_recovery_systems"
for r in $rs; do [ -f "$seed/systems/$r/model" ] || err "recovery system $r has no systems/$r/model on the restored ubuntu-seed"; done
for k in base gadget; do x=$(v $k); [ -z "$x" ] || [ -f "$data/system-data/var/lib/snapd/snaps/$x" ] || err "modeenv's $k $x isn't in system-data/var/lib/snapd/snaps on the restored ubuntu-data"; done
[ -f "$boot/device/model" ] || err "ubuntu-boot has no device/model"
[ "$ks" = "$wk" ] || echo "snapcore: warning: the restored modeenv's kernels ($ks) aren't the dump's ($wk): the backup was taken after a refresh; the restored tree is what boots" >&2
[ "$rs" = "$ws" ] || echo "snapcore: warning: the restored recovery systems ($rs) aren't the dump's ($ws)" >&2
[ -z "$errs" ] || {{ printf %s "$errs" >&2; echo "snapcore: $nbad mismatches between modeenv and the restored ubuntu-boot, ubuntu-seed and ubuntu-data" >&2; exit 1; }}
echo "snapcore: run mode boots $rk; recovery systems $rs"
"#
    )
}

/// "would be NOW bytes (HOW MUCH smaller or bigger)": exact, so that a change
/// of a few sectors never reads "750 MiB instead of the gadget's 750 MiB".
fn size_change(now: Option<u64>, was: u64) -> String {
    // autorewritten
    use crate::report::human;
    let Some(now) = now else {
        return "would have no size the layout says".into();
    };
    let which = if now < was { "smaller" } else { "bigger" };
    format!(
        "would be {now} bytes ({}, {} {which})",
        human(now),
        human(now.abs_diff(was))
    )
}

fn no_partition(r: &crate::snapcore::Role) -> String {
    format!("Ubuntu Core: the dump has no {} partition", r.partlabel)
}

impl Builder<'_> {
    /// The four partitions at snap-bootstrap's mount points: the restored
    /// system's tree, which no fstab line mounts.
    pub(crate) fn snapcore_mounts(&mut self, sc: &Value) -> Vec<(String, Cmd)> {
        let mut mounts = Vec::new();
        for r in &ROLES {
            match self.snapcore_mount(sc, r) {
                Ok(mount) => mounts.push((r.at.to_string(), mount)),
                Err(problem) => self.problems.push(problem),
            }
        }
        mounts
    }

    /// The mount of R's partition, or why there is none.
    fn snapcore_mount(&self, sc: &Value, r: &crate::snapcore::Role) -> Result<Cmd, String> {
        // autorewritten
        let name = r.partlabel;
        let p = part(sc, r.name).ok_or_else(|| no_partition(r))?;
        // An encrypted one's filesystem is on the opened LUKS2 volume.
        let source = if p.get_bool("encrypted") == Some(true) {
            p.str_at(&["luks", "dm_device"])
        } else {
            p.get_str("device")
        };
        let fstype = p.get_str("fstype").filter(|t| !t.is_empty());
        let (Some(source), Some(fstype)) = (source, fstype) else {
            return Err(format!(
                "Ubuntu Core: the dump doesn't say which filesystem {name} holds"
            ));
        };
        let node = self
            .names
            .dev(source)
            .ok_or_else(|| format!("Ubuntu Core: {name} is on {source}, which isn't restored"))?;
        let at = format!("{}{}", self.opts.target, r.at);
        let mount = Cmd::new(&["mount", "-t", fstype, "-o", "defaults", &node, &at]);
        Ok(mount.why(format!(
            "Ubuntu Core: {name}, at snap-bootstrap's mount point"
        )))
    }

    /// What version 1 doesn't restore on Ubuntu Core (plan problems), and
    /// what the plan should say (notes).
    fn snapcore_problems(&mut self, sc: &Value) {
        // autorewritten
        for refusal in strs(sc.get("refusals")) {
            self.problems
                .push(format!("the dump refused this system: {refusal}"));
        }
        if self.opts.new_uuids {
            self.problems.push("Ubuntu Core with --new-uuids isn't restored: snap-bootstrap finds the partitions by label and name, the sealed-key objects and the kept LUKS2 headers name their volumes".into());
        }
        let model =
            ["gadget", "architecture", "base"].map(|k| sc.str_at(&["model", k]).unwrap_or("?"));
        if model != ["pc", "amd64", "core24"] {
            let [gadget, architecture, base] = model;
            self.problems.push(format!(
                "Ubuntu Core: version 1 restores Ubuntu Core 24 on the amd64 pc gadget only; this model has gadget {gadget}, architecture {architecture}, base {base}"
            ));
        }
        let mode = sc.str_at(&["modeenv", "mode"]).unwrap_or("an unknown");
        if mode != "run" {
            self.problems.push(format!(
                "Ubuntu Core: the dump was made in {mode} mode, not run mode"
            ));
        }
        if let Some(status @ ("try" | "trying")) = sc.str_at(&["boot", "kernel_status"]) {
            self.problems.push(format!("Ubuntu Core: a kernel refresh was being tried when the dump was made (kernel_status={status}): dump and back up again once it has finished"));
        }
        for r in &ROLES {
            match part(sc, r.name) {
                Some(p) => self.snapcore_part_problems(r, p),
                None => self.problems.push(no_partition(r)),
            }
        }
        self.snapcore_unlocking(sc);
        if sc.u64_at(&["boot_areas", "bios_boot", "image_bytes"]) == Some(0) {
            self.notes.push("Ubuntu Core: the gadget's BIOS Boot partition is empty (the pc gadget of UC24 boots by UEFI only; its MBR code says \"Please boot in EFI mode\"), so the restored disk boots by UEFI only, as the source did".into());
        }
        if self.opts.no_nvram || self.opts.removable {
            self.notes.push("Ubuntu Core: --no-nvram and --removable change nothing: load makes no UEFI entry (shim's fallback on the restored seed makes it at the first boot), and the seed's EFI/boot/bootx64.efi is the removable path already".into());
        }
        self.notes.push("Ubuntu Core finds its partitions by label: boot the restored disk with the source's disk (or any other Ubuntu Core disk) detached".into());
    }

    /// The problems of P, R's partition: its size and its LUKS2 header.
    fn snapcore_part_problems(&mut self, r: &crate::snapcore::Role, p: &Value) {
        // autorewritten
        let name = r.partlabel;
        let dev = p.get_str("device").unwrap_or_default();
        // The gadget's geometry: only ubuntu-data may change size (the fit).
        if let Some(was) = p.get_u64("size_bytes").filter(|_| r.name != "data") {
            let there = self.layout.device(dev);
            let now = there.and_then(|d| d.get_u64("size_bytes"));
            if now != Some(was) {
                self.problems.push(format!("Ubuntu Core: {name} ({dev}) {} instead of the gadget's {was} bytes: only ubuntu-data may change size (--fit-largest or --fit)", size_change(now, was)));
            }
        }
        if p.get_bool("encrypted") == Some(true)
            && crate::luksheader::kept(&self.layout.v, dev).is_none()
        {
            self.problems.push(format!("Ubuntu Core: the dump kept no LUKS2 header of {name} ({dev}): a new one would have a new volume key, which neither the TPM-sealed keys nor the recovery key open; dump again as root with cryptsetup at hand"));
        }
    }

    /// How the restored system's first boot gets at its data: sealed keys,
    /// --new-machine's recover mode, or nothing to unlock.
    fn snapcore_unlocking(&mut self, sc: &Value) {
        // autorewritten
        let encrypted = sc.get_bool("encrypted") == Some(true);
        if encrypted {
            self.notes.push("Ubuntu Core: the LUKS2 header files the dump kept (by default in /run/bko-holt/luks-headers, RAM) must be kept with the dump: load reads them beside the layout, or in --luks-header-dir".into());
        }
        // DECISION(ubuntu-core-new-machine): an encrypted Ubuntu Core starts in recover mode only
        // with --new-machine. Alternative: do so by itself where the PC differs. User, 2026-11-14.
        if encrypted && self.opts.new_machine {
            match recover_system(sc) {
                Ok((_, why)) => self.notes.push(format!(
                    "Ubuntu Core, --new-machine: the restored seed's grubenv boots recover mode of {why}. On the first boot type the recovery key at the prompt on the screen; the data is then readable. A normal (run mode) boot on this machine needs a reinstall of Ubuntu Core: Ubuntu Core 24 doesn't re-provision onto another TPM, and bko-holt doesn't reseal (docs/design/ubuntu-core.md, Decision 2b)"
                )),
                Err(e) => self.problems.push(e),
            }
        } else if encrypted {
            // (A kept header nothing can read isn't written back: `luks_unread`.)
            if !super::luksunread::kept_unread(&self.layout.v) {
                self.notes.push("Ubuntu Core with TPM-sealed FDE: both LUKS2 headers come back byte for byte. On the same machine (the same TPM and Secure Boot variables, dbx included) it boots unattended only if nothing was resealed since the backup: a kernel, gadget or snapd refresh or a new recovery system after it reseals the keys and advances the TPM's policy counter, which revokes the restored sealed keys. On another TPM, after a firmware or dbx reset, or after such a reseal, run mode can't unlock and reboots in a loop: load with --new-machine, whose first boot is recover mode".into());
            }
        } else {
            if self.opts.new_machine {
                self.problems.push("--new-machine is for an encrypted Ubuntu Core: this one isn't, and boots on any machine as it is".into());
            }
            self.notes.push("Ubuntu Core (unencrypted): restored file for file; it boots unattended on any machine by UEFI".into());
        }
    }

    /// The boot stage on Ubuntu Core (docs/design/ubuntu-core.md, "load").
    pub(crate) fn snapcore_boot(&mut self, sc: &Value) -> Vec<Cmd> {
        // autorewritten
        self.snapcore_problems(sc);
        let t = self.opts.target.as_str();
        let mut steps = vec![
            Cmd::note(format!(
                "refuses to start unless {t}/{MARKER} is there: the restored ubuntu-data"
            )),
            self.atimes_cmd(t, "if-missing"),
        ];
        let as_it_was = "Ubuntu Core: ubuntu-seed, ubuntu-boot, ubuntu-save and ubuntu-data are restored as they were; no grub-install, no update-grub, no initramfs, no chroot, and no UEFI entry (shim's fallback on the restored seed makes it at the first boot)";
        self.notes.push(as_it_was.into());
        steps.push(Cmd::note(as_it_was));
        let kernels = strs(sc.at(&["modeenv", "current_kernels"])).join(" ");
        let systems = strs(sc.at(&["modeenv", "current_recovery_systems"])).join(" ");
        steps.push(
            Cmd::new(&["sh", "-c", &check_script(t, &kernels, &systems)])
                .why("modeenv's kernels and recovery systems are on the restored ubuntu-boot and ubuntu-seed, and the run-mode kernel is one of them")
                .warns(),
        );
        steps.extend(self.snapcore_boot_areas(sc));
        if self.opts.new_machine && sc.get_bool("encrypted") == Some(true) {
            // (No good recovery system: snapcore_unlocking says it.)
            if let Ok((label, _)) = recover_system(sc) {
                let grubenv = format!("{t}/run/mnt/ubuntu-seed/EFI/ubuntu/grubenv");
                let system = format!("snapd_recovery_system={label}");
                steps.push(
                    Cmd::new(&["grub-editenv", &grubenv, "set", "snapd_recovery_mode=recover", &system])
                        .why(format!("--new-machine: the first boot is recover mode of {label}, which asks for the recovery key (what `snap reboot --recover {label}` writes)")),
                );
            }
        }
        steps.push(
            log_copy(&format!("{t}/run/mnt/data/system-data"), &format!("{t}/{LOG}"))
                .why("this restore's log, on the restored system (/var/log is ubuntu-data's system-data/var/log)"),
        );
        steps.extend(self.boot_tail(t));
        steps
    }

    /// The step that writes the gadget's MBR code and BIOS Boot core.img
    /// back, byte for byte.
    fn snapcore_boot_areas(&mut self, sc: &Value) -> Option<Cmd> {
        // autorewritten
        let Some(areas) = sc.get("boot_areas").filter(|a| !a.is_null()) else {
            // (Couldn't be read: load/bootarea.rs says it.)
            if sc.get("boot_areas_error").is_none() {
                self.notes.push("Ubuntu Core: the dump has neither the MBR's boot code nor BIOS Boot's core.img, so the restored disk boots by UEFI only".into());
            }
            return None;
        };
        let disk = areas.get_str("disk").unwrap_or_default();
        let Some(target) = self.names.mapping.target_of(disk) else {
            self.problems.push(format!("Ubuntu Core: {disk}, the disk with the gadget's partitions, isn't mapped to a target"));
            return None;
        };
        let dev = format!("/dev/{target}");
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let script = boot_areas_script(&exe, &self.opts.layout, disk, &dev);
        Some(Cmd::new(&["sh", "-c", &script]).why(format!(
            "{disk} -> {dev}: the gadget's MBR code, and BIOS Boot's core.img when it has one, byte for byte (UEFI boots shim from the seed)"
        )))
    }
}

/// The `sh -c` script that runs `EXE snapcore-boot-areas LAYOUT DISK DEVICE`,
/// each word shell-quoted (a word with nothing to quote stays bare): bko-holt
/// may run from a stick mounted at a path with a space.
fn boot_areas_script(exe: &str, layout: &str, disk: &str, dev: &str) -> String {
    let [exe, layout, disk, dev] = [exe, layout, disk, dev].map(super::shell_quote);
    format!("{exe} snapcore-boot-areas {layout} {disk} {dev}")
}

/// `bko-holt snapcore-boot-areas LAYOUT DISK DEVICE`, and the same as
/// `bko-holt boot-areas` (not in the usage: run by load's boot stage):
/// writes the layout's boot areas back on DEVICE, the target of DISK: the
/// MBR's first 440 bytes (GRUB's boot.img, or Limine's stage 1; the disk id
/// and the partition table after them, bytes 440-511, are never written), and
/// what the loader keeps outside any file, where it was: Ubuntu Core's
/// core.img (`boot.snapcore.boot_areas`) at its BIOS Boot partition's start;
/// Tiny Hat's (`boot.tinyhat.boot_areas`) and `EasyOS`'s Limine stage 2
/// (`boot.easyos.boot_areas`) in the gap after the MBR, up to the first
/// partition, which must start where it did (sector 2048) on DEVICE's own
/// table.  Each is checked against its SHA-256 in the dump first.
pub fn boot_areas_main(args: &[String]) -> u8 {
    // autorewritten
    let [layout, disk, dev] = args else {
        eprintln!("usage: bko-holt boot-areas LAYOUT DISK DEVICE");
        return 2;
    };
    match write_boot_areas(layout, disk, dev) {
        Ok(wrote) if wrote.is_empty() => println!("snapcore-boot-areas: nothing to write"),
        Ok(wrote) => println!("snapcore-boot-areas: wrote {wrote} to {dev}"),
        Err(e) => {
            eprintln!("bko-holt snapcore-boot-areas: {e}");
            return 1;
        }
    }
    0
}

/// Writes them, and says what it wrote.  DEV is opened for writing only once
/// every check has passed.
fn write_boot_areas(layout: &str, disk: &str, dev: &str) -> Result<String, String> {
    // autorewritten
    use std::os::unix::fs::FileExt;
    let text = crate::bytes::read_to_string_bounded(layout.as_ref(), crate::LAYOUT_MAX)
        .map_err(|e| format!("{layout}: {e}"))?;
    let v = crate::json::parse(&text).map_err(|e| format!("{layout}: {e:?}"))?;
    let writes = boot_area_writes(&v, disk)?;
    if let Some(first) = gap_first_partition(&v) {
        check_first_partition(dev, first)?;
    }
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(dev)
        .map_err(|e| format!("{dev}: {e}"))?;
    let mut wrote = Vec::new();
    for (at, bytes, what) in &writes {
        let n = bytes.len();
        f.write_all_at(bytes, *at)
            .map_err(|e| format!("{dev}: writing {n} bytes at {at}: {e}"))?;
        wrote.push(format!("{what} ({n} bytes at {at})"));
    }
    f.sync_all().map_err(|e| format!("{dev}: {e}"))?;
    Ok(wrote.join(", "))
}

/// The gap ends where the first partition starts: the table the partition
/// stage wrote on DEV must say sector WANT, or nothing is written.
fn check_first_partition(dev: &str, want: u64) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::FileExt;
    let mut mbr = [0; 512];
    std::fs::File::open(dev)
        .map_err(|e| format!("{dev}: {e}"))?
        .read_exact_at(&mut mbr, 0)
        .map_err(|e| format!("{dev}: reading its MBR: {e}"))?;
    let have = mbr_first_start(&mbr).map_err(|e| format!("{dev}: {e}"))?;
    if have != want {
        return Err(format!(
            "{dev}: its first partition starts at sector {have}, not at {want} as the dump's did: the gap's core.img isn't written over it"
        ));
    }
    Ok(())
}

/// One write snapcore-boot-areas makes: (offset, bytes, what).
pub type Write = (u64, Vec<u8>, &'static str);

/// The bytes of the gap after the MBR on the images of Tiny Hat and `EasyOS`:
/// from sector 1 to their first partition.
const GAP_BYTES: u64 = (crate::tinyhat::P1_START - 1) * 512;

/// The layout's boot areas: Ubuntu Core's, else Tiny Hat's, else `EasyOS`'s.
fn areas(v: &Value) -> Option<&Value> {
    of(v)
        .or_else(|| super::tinyhat::of(v))
        .or_else(|| super::easyos::of(v))
        .and_then(|system| system.get("boot_areas"))
        .filter(|a| !a.is_null())
}

/// The sector the dump's first partition started at (boot areas A): 0, where
/// none can, when the dump doesn't say.
fn first_partition(a: &Value) -> u64 {
    a.get_u64("first_partition_lba").unwrap_or(0)
}

/// Where the first partition starts (in sectors) when the layout's boot
/// areas have a gap to write (Tiny Hat's, `EasyOS`'s): what the target's own
/// table must say before the gap is written.
pub fn gap_first_partition(v: &Value) -> Option<u64> {
    let a = areas(v)?;
    a.get("gap").filter(|g| !g.is_null())?;
    Some(first_partition(a))
}

/// The lowest start (in sectors) of an MBR's primary partitions that are
/// in use, from sector 0 as read: no 55AA signature, or no partition, is
/// an error.
pub fn mbr_first_start(mbr: &[u8]) -> Result<u64, String> {
    // autorewritten
    if mbr.len() < 512 || mbr[510..512] != [0x55, 0xaa] {
        return Err("its first sector has no MBR (no 55AA signature)".into());
    }
    // An entry's byte 4 is the partition's type (0: not in use), bytes 8 to
    // 11 its first sector.
    mbr[446..510]
        .chunks_exact(16)
        .filter(|entry| entry[4] != 0)
        .map(|entry| u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]))
        .filter(|&start| start != 0)
        .min()
        .map(u64::from)
        .ok_or_else(|| "its MBR has no partition".into())
}

/// Why `boot_area_writes` wouldn't write BYTES, which the dump calls WHAT:
/// the MBR's boot code, or with GAP (their record) the sectors after the
/// MBR.  The plans of Tiny Hat and `EasyOS` ask it, so that such a dump is
/// refused before a disk is written.
pub(super) fn area_fault(what: &str, bytes: &[u8], gap: Option<&Value>) -> Option<String> {
    // autorewritten
    let n = bytes.len();
    let Some(gap) = gap else {
        return (n > 440).then(|| format!("{what} in the dump is over 440 bytes"));
    };
    if gap.get_u64("first_sector") != Some(1) || n % 512 != 0 {
        return Some(format!(
            "{what} in the dump doesn't start at sector 1 in whole sectors"
        ));
    }
    (n as u64 > GAP_BYTES).then(|| {
        format!(
            "{what} ({n} bytes from sector 1) would reach the first partition at sector {}",
            crate::tinyhat::P1_START
        )
    })
}

/// The writes snapcore-boot-areas makes, in order, each area's only when the
/// dump has its bytes.
pub fn boot_area_writes(v: &Value, disk: &str) -> Result<Vec<Write>, String> {
    // autorewritten
    let a =
        areas(v).ok_or("the layout has no boot.snapcore.boot_areas nor boot.tinyhat.boot_areas")?;
    let from = a.get_str("disk");
    if from != Some(disk) {
        return Err(format!(
            "the layout's boot areas are {}'s, not {disk}'s",
            from.unwrap_or("no disk")
        ));
    }
    let writes = [mbr_code_write(a)?, bios_boot_write(a)?, gap_write(a)?];
    Ok(writes.into_iter().flatten().collect())
}

/// The bytes the dump holds as base64 TEXT, WHAT in messages: refused unless
/// their SHA-256 is SHA.
fn dumped(text: Option<&str>, sha: Option<&str>, what: &str) -> Result<Option<Vec<u8>>, String> {
    let Some(text) = text else {
        return Ok(None);
    };
    let bytes = crate::bytes::unbase64(text).ok_or_else(|| format!("{what}: not base64"))?;
    if sha != Some(crate::bytes::sha256_hex(&bytes).as_str()) {
        return Err(format!("{what}: its bytes aren't the dump's (SHA-256)"));
    }
    Ok(Some(bytes))
}

/// The MBR's boot code, at the disk's start: never past byte 440, where the
/// disk id and the partition table are.
fn mbr_code_write(a: &Value) -> Result<Option<Write>, String> {
    // autorewritten
    let what = "the MBR's boot code";
    let text = a.get_str("mbr_code_b64");
    let Some(code) = dumped(text, a.get_str("mbr_code_sha256"), what)? else {
        return Ok(None);
    };
    if code.len() > 440 {
        return Err(format!("{what} is over 440 bytes"));
    }
    Ok(Some((0, code, what)))
}

/// BIOS Boot's core.img, at the partition's start.  An empty one (the UC24 pc
/// gadget's: it is UEFI only, and its MBR code says "Please boot in EFI
/// mode") writes nothing there.
fn bios_boot_write(a: &Value) -> Result<Option<Write>, String> {
    // autorewritten
    let what = "BIOS Boot's core.img";
    let text = a.str_at(&["bios_boot", "image_b64"]);
    let img = dumped(text, a.str_at(&["bios_boot", "sha256"]), what)?;
    let Some(img) = img.filter(|i| !i.is_empty()) else {
        return Ok(None);
    };
    let start = a
        .u64_at(&["bios_boot", "start_bytes"])
        .ok_or("BIOS Boot has no start")?;
    let size = a.u64_at(&["bios_boot", "size_bytes"]).unwrap_or(0);
    if img.len() as u64 > size || start < 512 {
        return Err(format!("{what} doesn't fit where it was"));
    }
    Ok(Some((start, img, what)))
}

/// The gap of Tiny Hat (sectors 1 up to its last non-zero one, GRUB's
/// core.img) and of `EasyOS` (Limine's stage 2), written at sector 1, and the
/// sectors after it up to the first partition with zeros, as the source had
/// them: refused unless that partition started at sector 2048 and the gap
/// ends before it.
fn gap_write(a: &Value) -> Result<Option<Write>, String> {
    // autorewritten
    let what = "the gap's core.img";
    let text = a.str_at(&["gap", "image_b64"]);
    let Some(mut img) = dumped(text, a.str_at(&["gap", "sha256"]), what)? else {
        return Ok(None);
    };
    let (first, p1) = (first_partition(a), crate::tinyhat::P1_START);
    if first != p1 {
        return Err(format!(
            "the first partition started at sector {first}, not at {p1}: the gap after the MBR \
             isn't the one Tiny Hat's image has, and isn't written"
        ));
    }
    let n = img.len();
    if a.u64_at(&["gap", "first_sector"]) != Some(1) || n % 512 != 0 {
        return Err(format!("{what} doesn't start at sector 1 in whole sectors"));
    }
    if n as u64 > GAP_BYTES {
        return Err(format!(
            "{what} ({n} bytes from sector 1) would reach the first partition at sector {p1}"
        ));
    }
    img.resize(GAP_BYTES as usize, 0);
    let what = "the gap's core.img (sectors 1 to the first partition)";
    Ok(Some((512, img, what)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;
    use crate::load::{Stage, commands::Built};
    use crate::testutil::Tree;

    /// SCRIPT run by sh: whether it succeeded, its stdout and its stderr.
    fn run(script: &str) -> (bool, String, String) {
        // autorewritten
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(script)
            .output()
            .unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    /// Sets what is at PATH ("a.b.0.c") of V, whose parent must be there.
    fn set(v: &mut Value, path: &str, new: impl Into<Value>) {
        let mut steps: Vec<&str> = path.split('.').collect();
        let key = steps.pop().unwrap();
        v.at_mut(&steps).expect(path).put(key, new);
    }

    /// V with NEW at PATH.
    fn with(v: &Value, path: &str, new: impl Into<Value>) -> Value {
        let mut v = v.clone();
        set(&mut v, path, new);
        v
    }

    // The check of a restored tree.

    const SNAPD: &str = "/run/mnt/data/system-data/var/lib/snapd";
    const ON_BOOT: &str = "/run/mnt/ubuntu-boot";
    const RUN_KERNEL: &str = "/run/mnt/ubuntu-boot/EFI/ubuntu/kernel.efi";
    const SEED_SYSTEMS: &str = "/run/mnt/ubuntu-seed/systems";

    /// A restored tree as uc24-fde's: one kernel in modeenv (and an older one
    /// still on ubuntu-boot), two recovery systems.  Its path has a space.
    fn restored() -> Tree {
        // autorewritten
        let t = Tree::new("snapcore check");
        for snap in ["core24_2307", "pc_196"] {
            t.file(&format!("{SNAPD}/snaps/{snap}.snap"), "s");
        }
        for kernel in ["pc-kernel_3908", "pc-kernel_1803"] {
            t.file(
                &format!("{ON_BOOT}/EFI/ubuntu/{kernel}.snap/kernel.efi"),
                "k",
            );
        }
        for system in ["20240603", "bko-20261114"] {
            t.file(&format!("{SEED_SYSTEMS}/{system}/model"), "m");
        }
        t.symlink(RUN_KERNEL, "pc-kernel_3908.snap/kernel.efi")
            .file(
                &format!("{ON_BOOT}/device/model"),
                crate::snapcore::tests::MODEL_TEXT,
            );
        modeenv(&t, "", "");
        grubenv(&t, "snap_kernel=");
        t
    }

    /// T's modeenv: the guest's, with TO in FROM's place.
    fn modeenv(t: &Tree, from: &str, to: &str) {
        let text = crate::snapcore::tests::MODEENV_TEXT;
        assert!(text.contains(from), "{from}");
        t.file(&format!("{SNAPD}/modeenv"), text.replacen(from, to, 1));
    }

    /// T's run grubenv, with LINE.
    fn grubenv(t: &Tree, line: &str) {
        let block =
            crate::snapcore::tests::grubenv(&["kernel_status=", "snapd_extra_cmdline_args=", line]);
        t.file(&format!("{ON_BOOT}/EFI/ubuntu/grubenv"), block);
    }

    fn remove(t: &Tree, path: &str) {
        std::fs::remove_file(t.p(path)).unwrap();
    }

    /// `check_script` run on T for a dump with KERNELS and SYSTEMS.
    fn check(t: &Tree, kernels: &str, systems: &str) -> (bool, String, String) {
        run(&check_script(t.root().to_str().unwrap(), kernels, systems))
    }

    #[test]
    fn check_passes_what_boots() {
        // autorewritten
        let t = restored();
        let said = "snapcore: run mode boots pc-kernel_3908.snap; recovery systems 20240603 bko-20261114\n";
        let good = (true, said.to_string(), String::new());
        let (kernels, systems) = ("pc-kernel_3908.snap", "20240603 bko-20261114");
        assert_eq!(check(&t, kernels, systems), good);
        // GRUB's environment may name the kernel.
        grubenv(&t, "snap_kernel=pc-kernel_3908.snap");
        assert_eq!(check(&t, kernels, systems), good);
        // A backup after a refresh: warned of, not failed.
        let (ok, out, err) = check(&t, "pc-kernel_1803.snap", "20240603");
        assert!(ok && out == said, "{out}{err}");
        for want in [
            "snapcore: warning: the restored modeenv's kernels (pc-kernel_3908.snap) aren't the dump's (pc-kernel_1803.snap): ",
            "snapcore: warning: the restored recovery systems (20240603 bko-20261114) aren't the dump's (20240603)\n",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
    }

    /// Each thing that can be wrong with a restored tree, and all the check
    /// says of it.
    #[test]
    fn check_tells_every_mismatch() {
        // autorewritten
        type Break = fn(&Tree);
        let cases: &[(Break, &[&str])] = &[
            (
                |t| modeenv(t, "mode=run\n", "mode=recover\n"),
                &["modeenv says mode=recover, not run"],
            ),
            (
                |t| modeenv(t, "current_kernels=pc-kernel_3908.snap", "current_kernels="),
                &[
                    "modeenv names no current_kernels",
                    "EFI/ubuntu/kernel.efi points at pc-kernel_3908.snap/kernel.efi, not at one of modeenv's current_kernels ()",
                ],
            ),
            (
                |t| modeenv(t, "current_kernels=", "current_kernels=pc-kernel_1.snap,"),
                &[
                    "modeenv's kernel pc-kernel_1.snap has no EFI/ubuntu/pc-kernel_1.snap/kernel.efi on the restored ubuntu-boot",
                ],
            ),
            (
                |t| remove(t, RUN_KERNEL),
                &["ubuntu-boot has no EFI/ubuntu/kernel.efi symlink (the run-mode kernel)"],
            ),
            (
                |t| {
                    t.symlink(RUN_KERNEL, "pc-kernel_3908.snap/gone.efi");
                },
                &[
                    "EFI/ubuntu/kernel.efi points at pc-kernel_3908.snap/gone.efi, which isn't there",
                ],
            ),
            (
                |t| grubenv(t, "kernel_status=trying"),
                &["the run grubenv says kernel_status=trying: a kernel refresh was being tried"],
            ),
            (
                |t| modeenv(t, "current_recovery_systems=20240603,bko-20261114\n", ""),
                &["modeenv names no current_recovery_systems"],
            ),
            (
                |t| remove(t, &format!("{SNAPD}/snaps/pc_196.snap")),
                &[
                    "modeenv's gadget pc_196.snap isn't in system-data/var/lib/snapd/snaps on the restored ubuntu-data",
                ],
            ),
            (
                |t| remove(t, &format!("{ON_BOOT}/device/model")),
                &["ubuntu-boot has no device/model"],
            ),
            // Five at once: one run tells them all.
            (
                |t| {
                    remove(t, &format!("{SEED_SYSTEMS}/bko-20261114/model"));
                    remove(t, &format!("{SNAPD}/snaps/core24_2307.snap"));
                    t.symlink(RUN_KERNEL, "pc-kernel_1803.snap/kernel.efi");
                    grubenv(t, "kernel_status=try\nsnap_kernel=pc-kernel_1.snap");
                },
                &[
                    "EFI/ubuntu/kernel.efi points at pc-kernel_1803.snap/kernel.efi, not at one of modeenv's current_kernels (pc-kernel_3908.snap)",
                    "the run grubenv's snap_kernel=pc-kernel_1.snap isn't one of modeenv's current_kernels (pc-kernel_3908.snap)",
                    "the run grubenv says kernel_status=try: a kernel refresh was being tried",
                    "recovery system bko-20261114 has no systems/bko-20261114/model on the restored ubuntu-seed",
                    "modeenv's base core24_2307.snap isn't in system-data/var/lib/snapd/snaps on the restored ubuntu-data",
                ],
            ),
        ];
        for (spoil, wrong) in cases {
            let t = restored();
            spoil(&t);
            let (ok, out, err) = check(&t, "pc-kernel_3908.snap", "20240603 bko-20261114");
            assert!(!ok && out.is_empty(), "{wrong:?}: {out}{err}");
            let mut told: Vec<&str> = err
                .lines()
                .filter(|l| !l.starts_with("snapcore: warning: "))
                .map(|l| l.strip_prefix("snapcore: ").unwrap())
                .collect();
            let count = format!(
                "{} mismatches between modeenv and the restored ubuntu-boot, ubuntu-seed and ubuntu-data",
                wrong.len()
            );
            assert_eq!(told.pop(), Some(count.as_str()));
            assert_eq!(told, *wrong);
        }
        // Without modeenv there is nothing to check against.
        let t = restored();
        remove(&t, &format!("{SNAPD}/modeenv"));
        let gone =
            "snapcore: system-data/var/lib/snapd/modeenv isn't on the restored ubuntu-data\n";
        assert_eq!(check(&t, "", ""), (false, String::new(), gone.into()));
    }

    /// Ubuntu Core's atimes list covers run/mnt (its whole tree), and
    /// still leaves the rest of run/ out.
    #[test]
    #[cfg(target_os = "linux")]
    fn atimes_cover_run_mnt() {
        // autorewritten
        let t = Tree::new("snapcore-atimes");
        t.file(&format!("{SNAPD}/modeenv"), "m")
            .file("/run/other/x", "x")
            .file("/etc/x", "x");
        let root = t.root().to_str().unwrap();
        // The list, which ends each entry with a NUL.
        let list = |run_keep: Option<&str>| {
            let (ok, out, err) = run(&crate::load::commands::atimes_list(
                root,
                &[],
                &[],
                run_keep,
            ));
            assert!(ok, "{err}");
            out.replace('\0', "\n")
        };
        let l = list(Some("mnt"));
        assert!(
            l.contains(&format!("{SNAPD}/modeenv"))
                && l.contains("/etc/x")
                && !l.contains("/run/other"),
            "{l}"
        );
        let l = list(None);
        assert!(!l.contains("/run/mnt") && l.contains("/etc/x"), "{l}");
    }

    // Recover mode.

    /// The first good system with its model on the seed, in modeenv's order.
    #[test]
    fn recover_system_choice() {
        // autorewritten
        // GOOD in modeenv; the later system's entry comes first on the seed.
        let choice = |good: &str, model_of_first: &str, kernel_of_first: &str| {
            recover_system(&json(&format!(
                r#"{{"modeenv": {{"good_recovery_systems": {good}}}, "seed": {{"systems": [
                {{"label": "bko-20261114", "model": true, "kernel": "/snaps/pc-kernel_3908.snap"}},
                {{"label": "20240603", "model": {model_of_first}, "kernel": {kernel_of_first}}},
                {{"label": "20240603", "model": true, "kernel": "/snaps/pc-kernel_1.snap"}}]}}}}"#
            )))
        };
        let both = r#"["20240603", "bko-20261114"]"#;
        let kernel = r#""/snaps/pc-kernel_1803.snap""#;
        for (good, model, kernel, label, why) in [
            (
                both,
                "true",
                kernel,
                "20240603",
                "20240603, the first good recovery system (kernel pc-kernel_1803.snap): its kernel's",
            ),
            (
                both,
                "true",
                "null",
                "20240603",
                "20240603, the first good recovery system: its kernel's",
            ),
            // Without its model it is passed over, whatever a second entry
            // of the same label says.
            (
                both,
                "false",
                kernel,
                "bko-20261114",
                "bko-20261114, the first good recovery system (kernel pc-kernel_3908.snap): ",
            ),
            (both, r#""true""#, kernel, "bko-20261114", "bko-"),
            // Good, but not on the seed.
            (
                r#"["gone", "bko-20261114"]"#,
                "true",
                kernel,
                "bko-20261114",
                "bko-",
            ),
        ] {
            let (l, w) = choice(good, model, kernel).unwrap();
            assert_eq!(l, label);
            assert!(w.starts_with(why), "{why}: {w}");
        }
        for (good, model) in [
            ("[]", "true"),
            ("null", "true"),
            (r#"["20240603"]"#, "false"),
        ] {
            let e = choice(good, model, kernel).unwrap_err();
            assert!(
                e.starts_with("Ubuntu Core: --new-machine needs a good recovery system")
                    && e.ends_with("the dump has none"),
                "{e}"
            );
        }
    }

    // The plan.

    /// How the note that nothing is made anew begins.
    const AS_IT_WAS: &str = "Ubuntu Core: ubuntu-seed, ubuntu-boot, ubuntu-save and ubuntu-data \
                             are restored as they were; no grub-install, ";
    /// A dump without the MBR's code and BIOS Boot.
    const NO_AREAS: (&str, Value) = ("boot.snapcore.boot_areas", Value::Null);

    /// The plan of the corpus's GUEST for a disk vdb, with EDITS (paths and
    /// their new values) made to its dump and load's options ARGS.
    fn plan(guest: &str, edits: &[(&str, Value)], args: &[&str]) -> Built {
        // autorewritten
        use crate::load::{Parsed, commands, layout::Layout, parse_args, target::Mapping};
        let dump = format!(
            "{}/tests/corpus/{guest}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let mut v = json(&std::fs::read_to_string(dump).unwrap());
        for (path, value) in edits {
            set(&mut v, path, value.clone());
        }
        let words: Vec<String> = [&["/run/x/l.json", "--target", "/t"], args]
            .concat()
            .iter()
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(opts)) = parse_args(&words) else {
            panic!("{words:?}")
        };
        let to_vdb = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        commands::build(&Layout::from_json(v).unwrap(), &opts, &to_vdb)
    }

    /// Each value of boot.snapcore that is a problem, and all the plan says
    /// of it.  (The corpus's uc24 has none.)
    #[test]
    fn problems_of_the_dump() {
        // autorewritten
        let says = |path: &str, value: Value, want: &[&str]| {
            let built = plan("uc24", &[(&format!("boot.snapcore.{path}"), value)], &[]);
            assert_eq!(built.problems, *want, "{path}");
        };
        says(
            "refusals",
            vec!["one", "two"].into(),
            &[
                "the dump refused this system: one",
                "the dump refused this system: two",
            ],
        );

        let model = |key: &str, value: Value, has: &str| {
            let want = format!(
                "Ubuntu Core: version 1 restores Ubuntu Core 24 on the amd64 pc gadget only; this \
                 model has {has}"
            );
            says(key, value, &[&want]);
        };
        model(
            "model.gadget",
            "pi".into(),
            "gadget pi, architecture amd64, base core24",
        );
        model(
            "model.architecture",
            Value::Null,
            "gadget pc, architecture ?, base core24",
        );
        model(
            "model.base",
            "core22".into(),
            "gadget pc, architecture amd64, base core22",
        );

        let mode = "modeenv.mode";
        says(
            mode,
            "recover".into(),
            &["Ubuntu Core: the dump was made in recover mode, not run mode"],
        );
        says(
            mode,
            Value::Null,
            &["Ubuntu Core: the dump was made in an unknown mode, not run mode"],
        );

        for status in ["try", "trying"] {
            let want = format!(
                "Ubuntu Core: a kernel refresh was being tried when the dump was made \
                 (kernel_status={status}): dump and back up again once it has finished"
            );
            says("boot.kernel_status", status.into(), &[&want]);
        }
        says("boot.kernel_status", "".into(), &[]);

        let unmapped = "Ubuntu Core: vdz, the disk with the gadget's partitions, isn't mapped to a \
                        target";
        says("boot_areas.disk", "vdz".into(), &[unmapped]);
    }

    /// A partition that is missing, that the plan can't mount, or whose size
    /// isn't the gadget's.
    #[test]
    fn problems_of_the_partitions() {
        // autorewritten
        let says = |path: &str, value: Value, want: &[&str]| {
            let path = format!("boot.snapcore.partitions.{path}");
            let built = plan("uc24", &[(&path, value)], &[]);
            assert_eq!(built.problems, *want, "{path}");
        };
        // (For the mount, and for its size.)
        let no_seed = "Ubuntu Core: the dump has no ubuntu-seed partition";
        says("0.role", "x".into(), &[no_seed, no_seed]);
        let no_fs = "Ubuntu Core: the dump doesn't say which filesystem ubuntu-boot holds";
        says("1.fstype", "".into(), &[no_fs]);
        says("1.fstype", Value::Null, &[no_fs]);
        let no_source = "Ubuntu Core: the dump doesn't say which filesystem ubuntu-data holds";
        says("3.device", Value::Null, &[no_source]);

        // The layout has ubuntu-save (vda4) with 32 MiB, ubuntu-boot (vda3)
        // with 750.
        says(
            "2.size_bytes",
            33_554_944u64.into(),
            &[
                "Ubuntu Core: ubuntu-save (vda4) would be 33554432 bytes (32 MiB, 512 B smaller) \
                 instead of the gadget's 33554944 bytes: only ubuntu-data may change size \
                 (--fit-largest or --fit)",
            ],
        );
        says(
            "1.size_bytes",
            786_427_904u64.into(),
            &[
                "Ubuntu Core: ubuntu-boot (vda3) would be 786432000 bytes (750 MiB, 4 KiB bigger) \
                 instead of the gadget's 786427904 bytes: only ubuntu-data may change size \
                 (--fit-largest or --fit)",
            ],
        );
        says(
            "0.device",
            "vda9".into(),
            &[
                "Ubuntu Core: ubuntu-seed is on vda9, which isn't restored",
                "Ubuntu Core: ubuntu-seed (vda9) would have no size the layout says instead of \
                 the gadget's 1258291200 bytes: only ubuntu-data may change size (--fit-largest \
                 or --fit)",
            ],
        );
        // ubuntu-data may change, and what the dump doesn't say can't differ.
        says("3.size_bytes", 512u64.into(), &[]);
        says("0.size_bytes", Value::Null, &[]);
        // Encrypted only when it says so: no header is missed.
        says("2.encrypted", Value::Null, &[]);
    }

    /// What the options and an encrypted system's dump make a problem.
    #[test]
    fn problems_of_options_and_encryption() {
        // autorewritten
        // (Its header files aren't here, which other modules tell.)
        let has = |built: &Built, start: &str| built.problems.iter().any(|p| p.starts_with(start));
        let uuids = "Ubuntu Core with --new-uuids isn't restored";
        let machine = "--new-machine is for an encrypted Ubuntu Core: this one isn't";
        let built = plan("uc24", &[], &["--new-uuids", "--new-machine"]);
        assert!(has(&built, uuids), "{:?}", built.problems);
        assert!(has(&built, machine), "{:?}", built.problems);

        // The kept headers, and a system for recover mode.
        let save = "Ubuntu Core: the dump kept no LUKS2 header of ubuntu-save (vda4): ";
        let data = "Ubuntu Core: the dump kept no LUKS2 header of ubuntu-data (vda5): ";
        let system = "Ubuntu Core: --new-machine needs a good recovery system";
        let built = plan("uc24-fde", &[], &["--new-machine"]);
        for start in [save, data, system, machine, uuids] {
            assert!(!has(&built, start), "{start}: {:?}", built.problems);
        }
        let without = [
            ("storage.luks_headers", Value::Null),
            ("boot.snapcore.seed.systems", Value::Null),
        ];
        let built = plan("uc24-fde", &without, &["--new-machine"]);
        for start in [save, data, system] {
            assert!(has(&built, start), "{start}: {:?}", built.problems);
        }
    }

    /// The plan's notes on Ubuntu Core, all of them, in their order.
    #[test]
    fn notes_of_the_plan() {
        // autorewritten
        const HEADERS: &str = "Ubuntu Core: the LUKS2 header files the dump kept ";
        const TPM: &str = "Ubuntu Core with TPM-sealed FDE: both LUKS2 headers come back ";
        const RECOVER: &str = "Ubuntu Core, --new-machine: the restored seed's grubenv boots \
                               recover mode of 20240603, the first good recovery system (kernel ";
        const PLAIN: &str = "Ubuntu Core (unencrypted): restored file for file; ";
        const EMPTY: &str = "Ubuntu Core: the gadget's BIOS Boot partition is empty ";
        const FLAGS: &str = "Ubuntu Core: --no-nvram and --removable change nothing: ";
        const LABEL: &str = "Ubuntu Core finds its partitions by label: ";
        const NO_CODE: &str = "Ubuntu Core: the dump has neither the MBR's boot code nor ";
        let says = |guest: &str, edits: &[(&str, Value)], args: &[&str], want: &[&str]| {
            let built = plan(guest, edits, args);
            let ours: Vec<&String> = built
                .notes
                .iter()
                .filter(|n| n.starts_with("Ubuntu Core"))
                .collect();
            assert!(
                ours.len() == want.len() && ours.iter().zip(want).all(|(n, w)| n.starts_with(w)),
                "{guest} {edits:?} {args:?}: {want:#?}, not {ours:#?}"
            );
        };
        says("uc24", &[], &[], &[PLAIN, EMPTY, LABEL, AS_IT_WAS]);
        says(
            "uc24",
            &[],
            &["--new-machine"],
            &[PLAIN, EMPTY, LABEL, AS_IT_WAS],
        );
        let unsaid = ("boot.snapcore.encrypted", Value::Null);
        says("uc24", &[unsaid], &[], &[PLAIN, EMPTY, LABEL, AS_IT_WAS]);
        for arg in ["--no-nvram", "--removable"] {
            says(
                "uc24",
                &[],
                &[arg],
                &[PLAIN, EMPTY, FLAGS, LABEL, AS_IT_WAS],
            );
        }
        // A core.img, or a dump that doesn't say how long it is.
        for bytes in [512u64.into(), Value::Null] {
            let edit = ("boot.snapcore.boot_areas.bios_boot.image_bytes", bytes);
            says("uc24", &[edit], &[], &[PLAIN, LABEL, AS_IT_WAS]);
        }

        let encrypted = "uc24-fde";
        says(
            encrypted,
            &[],
            &[],
            &[HEADERS, TPM, EMPTY, LABEL, AS_IT_WAS],
        );
        says(
            encrypted,
            &[],
            &["--new-machine"],
            &[HEADERS, RECOVER, EMPTY, LABEL, AS_IT_WAS],
        );
        // A header nothing can read doesn't come back.
        let unread = "storage.disks.0.partitions.4.content.kept_header_unread";
        says(
            encrypted,
            &[(unread, "why".into())],
            &[],
            &[HEADERS, EMPTY, LABEL, AS_IT_WAS],
        );

        says(
            "uc24",
            &[NO_AREAS],
            &[],
            &[PLAIN, LABEL, AS_IT_WAS, NO_CODE],
        );
        // Boot areas the dump couldn't read are load/bootarea.rs's to tell.
        let error = ("boot.snapcore.boot_areas_error", "bad sector".into());
        let built = plan("uc24", &[NO_AREAS, error], &[]);
        assert!(!built.notes.iter().any(|n| n.starts_with(NO_CODE)));
    }

    /// Each partition's node, or its opened container's, at snap-bootstrap's
    /// mount point.
    #[test]
    fn mounts_of_the_plan() {
        // autorewritten
        for (guest, save, data) in [
            ("uc24", "/dev/vdb4", "/dev/vdb5"),
            (
                "uc24-fde",
                "/dev/mapper/ubuntu-save-bc000000-0000-4000-8000-000000000001",
                "/dev/mapper/ubuntu-data-bc000000-0000-4000-8000-000000000002",
            ),
        ] {
            // (The plan has them sorted by their mount points.)
            let want = [
                ("ext4", data, "data", "ubuntu-data"),
                ("ext4", "/dev/vdb3", "ubuntu-boot", "ubuntu-boot"),
                ("ext4", save, "ubuntu-save", "ubuntu-save"),
                ("vfat", "/dev/vdb2", "ubuntu-seed", "ubuntu-seed"),
            ]
            .map(|(fstype, node, at, name)| {
                format!(
                    "mount -t {fstype} -o defaults {node} /t/run/mnt/{at} # Ubuntu Core: {name}, \
                     at snap-bootstrap's mount point"
                )
            });
            let steps = steps(&plan(guest, &[], &[]), Stage::Mount);
            let mounts: Vec<&String> = steps.iter().filter(|s| s.starts_with("mount ")).collect();
            assert_eq!(mounts, want.iter().collect::<Vec<_>>(), "{guest}");
        }
    }

    /// The steps of STAGE, each as "ARGV # WHY", bash's scripts left out;
    /// "(warns) " before one whose warnings the terminal gets.
    fn steps(built: &Built, stage: Stage) -> Vec<String> {
        // autorewritten
        built
            .stage(stage)
            .iter()
            .map(|c| {
                let argv = match c.argv.as_slice() {
                    [bash, ..] if bash == "bash" => bash.clone(),
                    argv => argv.join(" "),
                };
                let warns = if c.warns { "(warns) " } else { "" };
                format!("{warns}{argv} # {}", c.why.as_deref().unwrap_or_default())
            })
            .collect()
    }

    /// The boot stage: the check, the boot areas, with --new-machine recover
    /// mode, the log, and the atimes last, when nothing reads the tree again.
    #[test]
    fn boot_stage_of_the_plan() {
        // autorewritten
        let exe = std::env::current_exe().unwrap();
        let exe = exe.to_str().unwrap();
        let check = check_script("/t", "pc-kernel_3908.snap", "20240603 label-1");
        let areas = boot_areas_script(exe, "/run/x/l.json", "vda", "/dev/vdb");
        let check =
            &*format!("(warns) sh -c {check} # modeenv's kernels and recovery systems are on ");
        let areas = &*format!("sh -c {areas} # vda -> /dev/vdb: the gadget's MBR code, ");
        let recover = "grub-editenv /t/run/mnt/ubuntu-seed/EFI/ubuntu/grubenv set \
                       snapd_recovery_mode=recover snapd_recovery_system=20240603 # \
                       --new-machine: the first boot is recover mode of 20240603, ";
        let data = "/t/run/mnt/data/system-data";
        let says = |guest: &str, edits: &[(&str, Value)], args: &[&str], middle: &[&str]| {
            let start = [
                &*format!(" # refuses to start unless {data}/var/lib/snapd/modeenv is there: "),
                "bash # the restored atimes ",
                &format!(" # {AS_IT_WAS}"),
            ];
            let end = [
                &*format!("{exe} log-copy {data} {data}/var/log/bko-holt # this restore's log, "),
                "bash # the atimes this stage's reads changed, put back",
            ];
            let want = [&start, middle, &end].concat();
            let mut steps = steps(&plan(guest, edits, args), Stage::Boot);
            // (Where bko-holt had keys, another module removes them.)
            steps.retain(|s| !s.starts_with("rm "));
            assert!(
                steps.len() == want.len() && steps.iter().zip(&want).all(|(s, w)| s.starts_with(w)),
                "{guest} {edits:?} {args:?}: {want:#?}, not {steps:#?}"
            );
        };
        says("uc24", &[], &[], &[check, areas]);
        says("uc24", &[], &["--new-machine"], &[check, areas]);
        says("uc24", &[NO_AREAS], &[], &[check]);
        says("uc24-fde", &[], &[], &[check, areas]);
        says(
            "uc24-fde",
            &[],
            &["--new-machine"],
            &[check, areas, recover],
        );
        let no_system = ("boot.snapcore.seed.systems", Value::Null);
        says(
            "uc24-fde",
            &[no_system],
            &["--new-machine"],
            &[check, areas],
        );
    }

    // The boot areas.

    const MBR_CODE: &str = "the MBR's boot code";
    const CORE_IMG: &str = "BIOS Boot's core.img";
    const GAP: &str = "the gap's core.img (sectors 1 to the first partition)";

    /// REC with BYTES as the dump keeps them, under the keys B64 and SHA256.
    fn blob(rec: Obj, b64: &str, sha256: &str, bytes: &[u8]) -> Obj {
        rec.set(b64, crate::bytes::base64(bytes))
            .set(sha256, crate::bytes::sha256_hex(bytes))
    }

    /// Ubuntu Core's boot areas: MBR code CODE, and CORE in a BIOS Boot of
    /// 1 MiB at 1 MiB.
    fn pc_areas(code: &[u8], core: &[u8]) -> Value {
        let bios_boot = Obj::new()
            .set("start_bytes", 1u64 << 20)
            .set("size_bytes", 1u64 << 20);
        let areas = Obj::new()
            .set("disk", "vda")
            .set("bios_boot", blob(bios_boot, "image_b64", "sha256", core));
        blob(areas, "mbr_code_b64", "mbr_code_sha256", code).build()
    }

    /// Tiny Hat's and `EasyOS`'s: MBR code CODE, and IMG in the gap after it.
    fn gap_areas(code: &[u8], img: &[u8]) -> Value {
        let gap = Obj::new().set("first_sector", 1u64);
        let areas = Obj::new()
            .set("disk", "vda")
            .set("first_partition_lba", 2048u64)
            .set("gap", blob(gap, "image_b64", "sha256", img));
        blob(areas, "mbr_code_b64", "mbr_code_sha256", code).build()
    }

    /// The layout of SYSTEM (its key under boot) with boot areas AREAS.
    fn layout(system: &str, areas: &Value) -> Value {
        let of_system = Obj::new().set("boot_areas", areas.clone());
        Obj::new()
            .set("boot", Obj::new().set(system, of_system))
            .build()
    }

    fn writes(system: &str, areas: &Value) -> Result<Vec<Write>, String> {
        boot_area_writes(&layout(system, areas), "vda")
    }

    /// An MBR with partitions of TYPE at START, nothing else in it.
    fn mbr(partitions: &[(u8, u32)]) -> Vec<u8> {
        let mut sector = vec![0; 512];
        for (i, (kind, start)) in partitions.iter().enumerate() {
            let entry = &mut sector[446 + 16 * i..][..16];
            entry[4] = *kind;
            entry[8..12].copy_from_slice(&start.to_le_bytes());
        }
        sector[510..].copy_from_slice(&[0x55, 0xaa]);
        sector
    }

    #[test]
    fn writes_the_mbr_code_and_bios_boot() {
        // autorewritten
        let (code, core) = ([0xeb; 440], [0x52; 1024]);
        let areas = pc_areas(&code, &core);
        let the_code: Write = (0, code.to_vec(), MBR_CODE);
        let the_core: Write = (1 << 20, core.to_vec(), CORE_IMG);
        let both = Ok(vec![the_code.clone(), the_core]);
        assert_eq!(writes("snapcore", &areas), both);
        // It may fill BIOS Boot.
        assert_eq!(
            writes("snapcore", &with(&areas, "bios_boot.size_bytes", 1024u64)),
            both
        );
        // UC24's empty BIOS Boot, wherever it is, and bytes the dump doesn't
        // have, whatever their hash: the MBR code only.
        for no_core in [
            with(&pc_areas(&code, &[]), "bios_boot.start_bytes", Value::Null),
            with(&areas, "bios_boot.image_b64", Value::Null),
            with(&areas, "bios_boot", Value::Null),
        ] {
            assert_eq!(writes("snapcore", &no_core), Ok(vec![the_code.clone()]));
        }
        let nothing = with(&areas, "bios_boot", Value::Null);
        let nothing = with(&nothing, "mbr_code_b64", Value::Null);
        assert_eq!(writes("snapcore", &nothing), Ok(vec![]));
    }

    /// The gap is written whole, up to sector 2048: zeros after its image.
    #[test]
    fn writes_the_gap_up_to_the_first_partition() {
        // autorewritten
        let code = [0xeb; 440];
        for (system, sectors) in [("tinyhat", 0), ("easyos", 3), ("tinyhat", 2047)] {
            let img = vec![0x52; sectors * 512];
            let mut whole = img.clone();
            whole.resize(2047 * 512, 0);
            let got = writes(system, &gap_areas(&code, &img)).unwrap();
            assert!(
                got == [(0, code.to_vec(), MBR_CODE), (512, whole, GAP)],
                "{system}, {sectors} sectors"
            );
        }
    }

    fn refuses(areas: &Value, want: &str) {
        assert_eq!(writes("snapcore", areas), Err(want.into()));
    }

    /// Bytes that aren't the dump's, or don't fit where they were; the first
    /// fault is told where there are two.
    #[test]
    fn refuses_mbr_code_and_bios_boot() {
        // autorewritten
        let (code, core) = ([0xeb; 440], [0x52; 1024]);
        let pc = pc_areas(&code, &core);
        refuses(
            &with(&pc, "disk", "vdb"),
            "the layout's boot areas are vdb's, not vda's",
        );
        refuses(
            &with(&pc, "disk", Value::Null),
            "the layout's boot areas are no disk's, not vda's",
        );

        let not_base64 = "the MBR's boot code: not base64";
        let not_the_dumps = "the MBR's boot code: its bytes aren't the dump's (SHA-256)";
        let too_long = "the MBR's boot code is over 440 bytes";
        let long = pc_areas(&[0xeb; 441], &core);
        refuses(&with(&pc, "mbr_code_b64", "*"), not_base64);
        refuses(&with(&pc, "mbr_code_sha256", "0"), not_the_dumps);
        refuses(&with(&pc, "mbr_code_sha256", Value::Null), not_the_dumps);
        refuses(&with(&long, "mbr_code_sha256", "0"), not_the_dumps);
        refuses(&long, too_long);
        refuses(&with(&long, "bios_boot.image_b64", "*"), too_long);

        let not_base64 = "BIOS Boot's core.img: not base64";
        let not_the_dumps = "BIOS Boot's core.img: its bytes aren't the dump's (SHA-256)";
        let no_start = "BIOS Boot has no start";
        let no_fit = "BIOS Boot's core.img doesn't fit where it was";
        refuses(&with(&pc, "bios_boot.image_b64", "*"), not_base64);
        refuses(&with(&pc, "bios_boot.sha256", "0"), not_the_dumps);
        refuses(&with(&pc, "bios_boot.start_bytes", Value::Null), no_start);
        refuses(&with(&pc, "bios_boot.start_bytes", 511u64), no_fit);
        refuses(&with(&pc, "bios_boot.size_bytes", 1023u64), no_fit);
        refuses(&with(&pc, "bios_boot.size_bytes", Value::Null), no_fit);
    }

    /// A gap that isn't sectors 1 to 2047 at most, before a partition at 2048.
    #[test]
    fn refuses_a_gap() {
        // autorewritten
        let gap = gap_areas(&[0xeb; 440], &[0x52; 1024]);
        let not_base64 = "the gap's core.img: not base64";
        let not_the_dumps = "the gap's core.img: its bytes aren't the dump's (SHA-256)";
        refuses(&with(&gap, "gap.image_b64", "*"), not_base64);
        refuses(&with(&gap, "gap.sha256", "0"), not_the_dumps);

        for (lba, sector) in [
            (Value::from(4096u64), 4096),
            (63u64.into(), 63),
            (Value::Null, 0),
        ] {
            let want = format!(
                "the first partition started at sector {sector}, not at 2048: the gap after the \
                 MBR isn't the one Tiny Hat's image has, and isn't written"
            );
            refuses(&with(&gap, "first_partition_lba", lba), &want);
        }

        let odd = "the gap's core.img doesn't start at sector 1 in whole sectors";
        refuses(&with(&gap, "gap.first_sector", 2u64), odd);
        refuses(&with(&gap, "gap.first_sector", Value::Null), odd);
        refuses(&gap_areas(&[], &[0x52; 513]), odd);
        refuses(
            &gap_areas(&[], &vec![0x52; 2048 * 512]),
            "the gap's core.img (1048576 bytes from sector 1) would reach the first partition at \
             sector 2048",
        );
    }

    /// The boot areas are those of the first system the layout has, even when
    /// it has none.
    #[test]
    fn whose_boot_areas() {
        // autorewritten
        let none = Err(
            "the layout has no boot.snapcore.boot_areas nor boot.tinyhat.boot_areas".to_string(),
        );
        let empty = json(r#"{"disk": "vda"}"#);
        assert_eq!(writes("snapcore", &empty), Ok(vec![]));
        assert_eq!(writes("snapcore", &Value::Null), none);
        assert_eq!(writes("other", &empty), none);
        let both = layout("tinyhat", &empty);
        let with_snapcore = |sc: Value| boot_area_writes(&with(&both, "boot.snapcore", sc), "vda");
        assert_eq!(with_snapcore(Obj::new().build()), none);
        // (Not Ubuntu Core.)
        assert_eq!(with_snapcore(Value::Null), Ok(vec![]));
        assert_eq!(with_snapcore(5u64.into()), Ok(vec![]));
    }

    #[test]
    fn first_partition_of_a_gap() {
        // autorewritten
        let first = |areas: &Value| gap_first_partition(&layout("easyos", areas));
        let areas = gap_areas(&[], &[]);
        assert_eq!(first(&areas), Some(2048));
        assert_eq!(first(&with(&areas, "first_partition_lba", 63u64)), Some(63));
        assert_eq!(
            first(&with(&areas, "first_partition_lba", Value::Null)),
            Some(0)
        );
        // A gap without an image is one; none at all isn't.
        assert_eq!(first(&with(&areas, "gap", Obj::new())), Some(2048));
        assert_eq!(first(&with(&areas, "gap", Value::Null)), None);
        assert_eq!(first(&pc_areas(&[], &[])), None);
        assert_eq!(first(&Value::Null), None);
    }

    #[test]
    fn first_start_in_an_mbr() {
        // autorewritten
        // The lowest, not the first; not an empty entry's, nor a start of 0.
        let table = mbr(&[(0x83, 0x0102_0304), (0xef, 4096), (0, 63), (0x83, 0)]);
        assert_eq!(mbr_first_start(&table), Ok(4096));
        assert_eq!(
            mbr_first_start(&mbr(&[(0x83, 0x8102_0304)])),
            Ok(0x8102_0304)
        );
        // The fourth entry counts, and what comes after the sector doesn't.
        let last = mbr(&[(0, 0), (0, 0), (0, 0), (0x83, 2048)]);
        assert_eq!(mbr_first_start(&[last, vec![0xff; 512]].concat()), Ok(2048));

        let no_partition = Err("its MBR has no partition".to_string());
        assert_eq!(mbr_first_start(&mbr(&[])), no_partition);
        assert_eq!(mbr_first_start(&mbr(&[(0, 63), (0x83, 0)])), no_partition);
        let no_mbr = Err("its first sector has no MBR (no 55AA signature)".to_string());
        for at in [510, 511] {
            let mut unsigned = table.clone();
            unsigned[at] = 0;
            assert_eq!(mbr_first_start(&unsigned), no_mbr);
        }
        assert_eq!(mbr_first_start(&table[..511]), no_mbr);
        assert_eq!(mbr_first_start(&[]), no_mbr);
    }

    /// What the plans of Tiny Hat and `EasyOS` refuse is what
    /// `boot_area_writes` would.
    #[test]
    fn faults_of_an_area() {
        // autorewritten
        let gap = json(r#"{"first_sector": 1}"#);
        let fault = |len: usize, gap: Option<&Value>| area_fault("X", &vec![1; len], gap);
        assert_eq!(fault(440, None), None);
        assert_eq!(
            fault(441, None).as_deref(),
            Some("X in the dump is over 440 bytes")
        );
        assert_eq!(fault(0, Some(&gap)), None);
        assert_eq!(fault(2047 * 512, Some(&gap)), None);
        assert_eq!(
            fault(2048 * 512, Some(&gap)).as_deref(),
            Some("X (1048576 bytes from sector 1) would reach the first partition at sector 2048")
        );
        let odd = Some("X in the dump doesn't start at sector 1 in whole sectors");
        assert_eq!(fault(2048 * 512 + 1, Some(&gap)).as_deref(), odd);
        for gap in [r#"{"first_sector": 2}"#, "{}", "null"] {
            assert_eq!(fault(512, Some(&json(gap))).as_deref(), odd, "{gap}");
        }
    }

    // The command.

    /// `RustAudit1` H8-03: bko-holt run from a path with a space, quotes, $,
    /// a backtick and a newline is still one word; a plain one stays bare.
    #[test]
    fn boot_areas_script_quotes_its_words() {
        // autorewritten
        assert_eq!(
            boot_areas_script(
                "/usr/local/bin/bko-holt",
                "/run/x/l.json",
                "vda",
                "/dev/vdb"
            ),
            "/usr/local/bin/bko-holt snapcore-boot-areas /run/x/l.json vda /dev/vdb"
        );
        let t = Tree::new("snapcore-exe");
        let dir = format!("{}/BKO STICK'\"$HOME`id`\nx", t.root().display());
        std::fs::create_dir_all(&dir).unwrap();
        let exe = format!("{dir}/bko-holt");
        let prints_its_words = "#!/bin/sh\nfor a in \"$@\"; do printf '%s|' \"$a\"; done\n";
        std::fs::write(&exe, prints_its_words).unwrap();
        crate::testutil::executable(&exe);
        let layout = format!("{dir}/l a.json");
        let (ok, out, err) = run(&boot_areas_script(&exe, &layout, "vd a", "/dev/v'db"));
        assert!(ok, "{err}");
        assert_eq!(out, format!("snapcore-boot-areas|{layout}|vd a|/dev/v'db|"));
    }

    /// The command run on DISK, a file standing in for the target: its exit
    /// code, and the disk after it.
    fn boot_areas_on(disk: &[u8], layout: &str, name: &str) -> (u8, Vec<u8>) {
        let t = Tree::new("snapcore-areas");
        t.file("/layout.json", layout).file("/disk", disk);
        let p = |x: &str| t.p(x).to_str().unwrap().to_string();
        let code = boot_areas_main(&[p("/layout.json"), name.into(), p("/disk")]);
        (code, std::fs::read(t.p("/disk")).unwrap())
    }

    /// The areas' bytes and no others, the disk id and the partition table
    /// among those left alone.
    #[test]
    fn boot_areas_writes_the_disk() {
        // autorewritten
        let (code, core) = ([0xeb; 440], [0x52; 1024]);
        let mut disk = vec![0x99; 3 << 20];
        disk[..512].copy_from_slice(&mbr(&[(0x83, 2048)]));

        let mut want = disk.clone();
        want[..440].copy_from_slice(&code);
        want[1 << 20..][..1024].copy_from_slice(&core);
        let pc = layout("snapcore", &pc_areas(&code, &core));
        assert!(boot_areas_on(&disk, &pc.compact(), "vda") == (0, want));

        let mut want = disk.clone();
        want[..440].copy_from_slice(&code);
        want[512..2048 * 512].fill(0);
        want[512..][..1024].copy_from_slice(&core);
        let gap = layout("tinyhat", &gap_areas(&code, &core));
        assert!(boot_areas_on(&disk, &gap.compact(), "vda") == (0, want));

        // Nothing to write is no error.
        let nothing = layout("snapcore", &json(r#"{"disk": "vda"}"#));
        assert!(boot_areas_on(&disk, &nothing.compact(), "vda") == (0, disk));
    }

    /// Whatever is wrong, no byte is written: not even the MBR's code, when
    /// only the gap can't be.
    #[test]
    fn boot_areas_writes_all_or_nothing() {
        // autorewritten
        let code = [0xeb; 440];
        let pc = layout("snapcore", &pc_areas(&code, &[0x52; 512])).compact();
        let gap = layout("easyos", &gap_areas(&code, &[0x52; 512])).compact();
        let wrong_hash = with(&gap_areas(&code, &[0x52; 512]), "gap.sha256", "0");
        let bad_gap = layout("easyos", &wrong_hash).compact();
        let disk = |table: &[(u8, u32)]| [mbr(table), vec![0x99; 2 << 20]].concat();
        let good = disk(&[(0x83, 2048)]);
        for (disk, layout, name) in [
            (&good, "{", "vda"),
            (&good, "{}", "vda"),
            (&good, &pc, "vdb"),
            (&good, &bad_gap, "vda"),
            // The table on the target isn't the dump's, or isn't there.
            (&disk(&[(0x83, 4096)]), &gap, "vda"),
            (&disk(&[(0x83, 2048), (0x83, 1024)]), &gap, "vda"),
            (&disk(&[]), &gap, "vda"),
            (&vec![0x99; 2 << 20], &gap, "vda"),
            (&vec![0x99; 100], &gap, "vda"),
        ] {
            let (code, after) = boot_areas_on(disk, layout, name);
            assert_eq!(code, 1, "{layout:.60}");
            assert!(after == *disk, "{layout:.60}");
        }

        // No layout, or no device (which isn't made); other words than three.
        let t = Tree::new("snapcore-areas");
        t.file("/layout.json", &pc).file("/disk", &good);
        let p = |x: &str| t.p(x).to_str().unwrap().to_string();
        let (layout, disk) = (p("/layout.json"), p("/disk"));
        let vda = || "vda".to_string();
        assert_eq!(boot_areas_main(&[p("/none"), vda(), disk.clone()]), 1);
        assert_eq!(boot_areas_main(&[layout.clone(), vda(), p("/none")]), 1);
        assert!(!t.p("/none").exists());
        assert_eq!(boot_areas_main(&[]), 2);
        assert_eq!(boot_areas_main(&[layout.clone(), vda()]), 2);
        assert_eq!(boot_areas_main(&[layout, vda(), disk, vda()]), 2);
        assert!(std::fs::read(t.p("/disk")).unwrap() == good);
    }
}
