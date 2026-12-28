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
    use crate::testutil::Tree;

    fn run(script: &str) -> (bool, String, String) {
        // autoreviewed: original kept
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

    /// `RustAudit1` H8-03: bko-holt run from a path with a space, quotes, $,
    /// a backtick and a newline is still one word; a plain one stays bare.
    #[test]
    fn boot_areas_script_quotes_its_words() {
        // autoreviewed: original kept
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
        std::fs::write(
            &exe,
            "#!/bin/sh\nfor a in \"$@\"; do printf '%s|' \"$a\"; done\n",
        )
        .unwrap();
        crate::testutil::executable(&exe);
        let layout = format!("{dir}/l a.json");
        let (ok, out, err) = run(&boot_areas_script(&exe, &layout, "vda", "/dev/vdb"));
        assert!(ok, "{err}");
        assert_eq!(out, format!("snapcore-boot-areas|{layout}|vda|/dev/vdb|"));
    }

    /// A restored tree as uc24-fde's: one kernel, two recovery systems.
    fn tree() -> Tree {
        // autoreviewed: original kept
        let t = Tree::new("snapcore-check");
        let m = "/run/mnt/data/system-data/var/lib/snapd";
        t.file(
            &format!("{m}/modeenv"),
            crate::snapcore::tests::MODEENV_TEXT,
        )
        .file(&format!("{m}/snaps/core24_2307.snap"), "s")
        .file(&format!("{m}/snaps/pc_196.snap"), "s")
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_3908.snap/kernel.efi",
            "k",
        )
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/pc-kernel_1803.snap/kernel.efi",
            "k",
        )
        .symlink(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/kernel.efi",
            "pc-kernel_3908.snap/kernel.efi",
        )
        .file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
            crate::snapcore::tests::grubenv(&["kernel_status=", "snapd_extra_cmdline_args="]),
        )
        .file(
            "/run/mnt/ubuntu-boot/device/model",
            crate::snapcore::tests::MODEL_TEXT,
        )
        .file("/run/mnt/ubuntu-seed/systems/20240603/model", "m")
        .file("/run/mnt/ubuntu-seed/systems/bko-20261114/model", "m");
        t
    }

    #[test]
    fn check_passes_and_fails() {
        // autoreviewed: original kept
        let root = |t: &Tree| t.root().to_string_lossy().into_owned();
        let t = tree();
        let (ok, out, err) = run(&check_script(
            &root(&t),
            "pc-kernel_3908.snap",
            "20240603 bko-20261114",
        ));
        assert!(ok && err.is_empty(), "{out}{err}");
        assert!(
            out.contains(
                "run mode boots pc-kernel_3908.snap; recovery systems 20240603 bko-20261114"
            ),
            "{out}"
        );
        // A backup after a refresh: warned, not failed.
        let (ok, _, err) = run(&check_script(&root(&t), "pc-kernel_1803.snap", "20240603"));
        assert!(
            ok && err.contains("warning: the restored modeenv's kernels")
                && err.contains("warning: the restored recovery systems"),
            "{err}"
        );
        // Five things wrong at once.
        std::fs::remove_file(t.p("/run/mnt/ubuntu-seed/systems/bko-20261114/model")).unwrap();
        std::fs::remove_file(t.p("/run/mnt/data/system-data/var/lib/snapd/snaps/core24_2307.snap"))
            .unwrap();
        t.symlink(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/kernel.efi",
            "pc-kernel_1803.snap/kernel.efi",
        );
        t.file(
            "/run/mnt/ubuntu-boot/EFI/ubuntu/grubenv",
            crate::snapcore::tests::grubenv(&["kernel_status=try", "snap_kernel=pc-kernel_1.snap"]),
        );
        let (ok, _, err) = run(&check_script(
            &root(&t),
            "pc-kernel_3908.snap",
            "20240603 bko-20261114",
        ));
        assert!(!ok, "{err}");
        for want in [
            "recovery system bko-20261114 has no systems/bko-20261114/model on the restored ubuntu-seed",
            "modeenv's base core24_2307.snap isn't in system-data/var/lib/snapd/snaps",
            "EFI/ubuntu/kernel.efi points at pc-kernel_1803.snap/kernel.efi, not at one of modeenv's current_kernels (pc-kernel_3908.snap)",
            "the run grubenv's snap_kernel=pc-kernel_1.snap isn't one of modeenv's current_kernels",
            "the run grubenv says kernel_status=try",
        ] {
            assert!(err.contains(want), "{want}: {err}");
        }
        assert!(err.trim_end().ends_with("snapcore: 5 mismatches between modeenv and the restored ubuntu-boot, ubuntu-seed and ubuntu-data"), "{err}");
        // No kernel.efi at all, no modeenv at all.
        std::fs::remove_file(t.p("/run/mnt/ubuntu-boot/EFI/ubuntu/kernel.efi")).unwrap();
        let (ok, _, err) = run(&check_script(&root(&t), "", ""));
        assert!(
            !ok && err.contains("ubuntu-boot has no EFI/ubuntu/kernel.efi symlink"),
            "{err}"
        );
        std::fs::remove_file(t.p("/run/mnt/data/system-data/var/lib/snapd/modeenv")).unwrap();
        let (ok, _, err) = run(&check_script(&root(&t), "", ""));
        assert!(
            !ok && err.contains("modeenv isn't on the restored ubuntu-data"),
            "{err}"
        );
    }

    /// Ubuntu Core's atimes list covers run/mnt (its whole tree), and
    /// still leaves the rest of run/ out.
    #[test]
    #[cfg(target_os = "linux")]
    fn atimes_cover_run_mnt() {
        // autoreviewed: original kept
        let t = Tree::new("snapcore-atimes");
        t.file("/run/mnt/data/system-data/var/lib/snapd/modeenv", "m")
            .file("/run/other/x", "x")
            .file("/etc/x", "x");
        let root = t.root().to_string_lossy().into_owned();
        let list = |run_mnt: bool| {
            let cmd = format!(
                "{} > {root}/list",
                super::super::commands::atimes_list(&root, &[], &[], run_mnt.then_some("mnt"))
            );
            assert!(run(&cmd).0, "{cmd}");
            std::fs::read(t.p("/list"))
                .unwrap()
                .split(|&b| b == 0)
                .map(|e| String::from_utf8_lossy(e).into_owned())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let l = list(true);
        assert!(
            l.contains("/run/mnt/data/system-data/var/lib/snapd/modeenv")
                && l.contains("/etc/x")
                && !l.contains("/run/other"),
            "{l}"
        );
        let l = list(false);
        assert!(!l.contains("/run/mnt") && l.contains("/etc/x"), "{l}");
    }

    fn sc(json: &str) -> Value {
        crate::json::parse(json).unwrap()
    }

    #[test]
    fn recover_system_choice() {
        // autoreviewed: original kept
        let v = sc(
            r#"{"modeenv": {"good_recovery_systems": ["20240603", "bko-20261114"]}, "seed": {"systems": [
            {"label": "20240603", "model": true, "kernel": "/snaps/pc-kernel_1803.snap"},
            {"label": "bko-20261114", "model": true, "kernel": "/snaps/pc-kernel_3908.snap"}]}}"#,
        );
        let (l, why) = recover_system(&v).unwrap();
        assert_eq!(l, "20240603");
        assert!(why.contains("(kernel pc-kernel_1803.snap)"), "{why}");
        // The first good one without its model is passed over.
        let v = sc(
            r#"{"modeenv": {"good_recovery_systems": ["20240603", "bko-20261114"]}, "seed": {"systems": [
            {"label": "20240603", "model": false, "kernel": "/snaps/pc-kernel_1803.snap"},
            {"label": "bko-20261114", "model": true, "kernel": "/snaps/pc-kernel_3908.snap"}]}}"#,
        );
        assert_eq!(recover_system(&v).unwrap().0, "bko-20261114");
        assert!(
            recover_system(&sc(
                r#"{"modeenv": {"good_recovery_systems": []}, "seed": {"systems": []}}"#
            ))
            .unwrap_err()
            .contains("no")
        );
    }

    #[test]
    fn boot_areas() {
        // autoreviewed: original kept
        let code = vec![0xebu8; 440];
        let core = vec![0x52u8; 1024];
        let v = sc(&format!(
            r#"{{"boot": {{"snapcore": {{"boot_areas": {{"disk": "vda", "mbr_code_b64": "{}", "mbr_code_sha256": "{}", "bios_boot": {{"partition": "vda1", "start_bytes": 1048576, "size_bytes": 1048576, "image_b64": "{}", "sha256": "{}"}}}}}}}}}}"#,
            crate::bytes::base64(&code),
            crate::bytes::sha256_hex(&code),
            crate::bytes::base64(&core),
            crate::bytes::sha256_hex(&core)
        ));
        let w = boot_area_writes(&v, "vda").unwrap();
        assert_eq!(
            w.iter().map(|(o, b, _)| (*o, b.len())).collect::<Vec<_>>(),
            vec![(0, 440), (1_048_576, 1024)]
        );
        assert!(
            boot_area_writes(&v, "vdb")
                .unwrap_err()
                .contains("vda's, not vdb's")
        );
        // UC24's empty BIOS Boot: the MBR code only.
        let empty = crate::json::parse(
            &v.compact()
                .replace(&crate::bytes::base64(&core), "")
                .replace(
                    &crate::bytes::sha256_hex(&core),
                    &crate::bytes::sha256_hex(&[]),
                ),
        )
        .unwrap();
        assert_eq!(boot_area_writes(&empty, "vda").unwrap().len(), 1);
        let bad = crate::json::parse(
            &v.compact()
                .replace(&crate::bytes::sha256_hex(&core), &"0".repeat(64)),
        )
        .unwrap();
        assert!(
            boot_area_writes(&bad, "vda")
                .unwrap_err()
                .contains("core.img: its bytes aren't the dump's")
        );
        // Written to a file standing in for the target disk.
        let t = Tree::new("snapcore-areas");
        t.file("/layout.json", v.compact())
            .file("/disk", vec![0u8; 3 << 20]);
        let p = |x: &str| t.p(x).to_string_lossy().into_owned();
        assert_eq!(
            boot_areas_main(&[p("/layout.json"), "vda".into(), p("/disk")]),
            0
        );
        let d = std::fs::read(t.p("/disk")).unwrap();
        assert!(
            d[..440] == code[..]
                && d[440..1_048_576].iter().all(|&b| b == 0)
                && d[1_048_576..1_048_576 + 1024] == core[..]
                && d[1_048_576 + 1024] == 0
        );
    }
}
