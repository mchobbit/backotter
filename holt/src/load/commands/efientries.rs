//! The firmware's boot entries (`efibootmgr`) made again.

use super::Builder;
use super::cmd::Cmd;
use super::names::{num, s};
use crate::json::Value;
use crate::load::layout::{Disk, Part, TableKind};
use crate::load::{RUN_DIR, shell_quote};

/// `bko-holt efi-dedupe DEV PART LOADER` (efidedupe.rs), just before
/// `efibootmgr --create` makes that entry: NVRAM's entries for the same
/// partition and loader, which an earlier restore onto this machine made,
/// deleted, so that each restore doesn't add another copy.
pub(crate) fn efi_dedupe(dev: &str, part: u32, loader: &str) -> Cmd {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    Cmd::new(&[exe.as_str(), "efi-dedupe", dev, &part.to_string(), loader])
        .why("NVRAM's entries for this partition and loader, from an earlier restore here, deleted")
        .warns()
}

/// How well X fits the partition a UEFI entry's HD(N,MBR,SIGNATURE,START,
/// SIZE) names (P its `partition`): 2 at START for SIZE sectors, where the
/// entry gives them, and numbered N; 1 numbered N alone, as layout.rs ties
/// a primary one for an older dump; 0 not at all.  A logical one is known
/// by where it is alone where the entry says: the firmware's and the
/// kernel's numbers of those needn't agree.
fn entry_part(p: &Value, n: u64, x: &Part) -> u8 {
    let (start, sectors) = (
        num(p, "start_lba").filter(|&v| v != 0),
        num(p, "sectors").filter(|&v| v != 0),
    );
    let given = start.is_some() || sectors.is_some();
    let placed =
        given && start.is_none_or(|a| x.start_lba == a) && sectors.is_none_or(|z| x.sectors == z);
    let numbered = u64::from(x.number) == n;
    match (placed, numbered) {
        (true, true) => 2,
        (true, false) if n > 4 => 2,
        (false, true) if n <= 4 || !given => 1,
        _ => 0,
    }
}

/// A UEFI entry's optional data (the bytes after its device path).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OptionalData {
    /// UCS-2 text, as `efibootmgr --unicode` writes it (no final NUL).
    Text(String),
    Bytes(Vec<u8>),
}

/// The dumped entry E's optional data, from the tail of its load option
/// (`optional_data_bytes` of `load_option_hex)`: None when it has none.
pub(crate) fn efi_optional_data(e: &Value) -> Option<OptionalData> {
    let n = num(e, "optional_data_bytes").filter(|&n| n > 0)? as usize;
    let hex = s(e, "load_option_hex")?;
    let raw: Vec<u8> = (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let b = raw.get(raw.len().checked_sub(n)?..)?.to_vec();
    if b.len() % 2 == 0 {
        let mut units: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        if let Ok(t) = String::from_utf16(&units) {
            if !t.is_empty() && t.chars().all(|c| !c.is_control()) {
                return Some(OptionalData::Text(t));
            }
        }
    }
    Some(OptionalData::Bytes(b))
}

impl Builder<'_> {
    /// The note of UEFI entry E (DESC) on a dos table, HD(N,MBR,SIGNATURE,
    /// START,SIZE), when the dump ties no partition to it: it isn't
    /// recreated, said rather than dropped unseen.  None for an entry not
    /// on a dos table, or on no disk being restored: one on a disk the
    /// restore leaves alone is made nowhere and unsaid (`efi_entries`), as
    /// one on no disk of the layout's.  The signature may be zero, and more
    /// than one disk may have it (a table copied with `sfdisk -d | sfdisk`);
    /// the entry is on those of them whose partition fits it best
    /// (`entry_part`), or may be on any of them where none has it.
    fn untied_dos_entry(&self, e: &Value, desc: &str) -> Option<String> {
        let p = e.get("partition")?;
        if p.get("table").and_then(Value::as_str) != Some("dos") {
            return None;
        }
        let file = s(e, "file")?;
        let n = num(p, "number")?;
        let sig = p
            .get("uuid")
            .and_then(Value::as_str)
            .and_then(|u| u32::from_str_radix(u, 16).ok())?;
        let id = format!("0x{sig:08x}");
        let sharing: Vec<&Disk> = self
            .layout
            .disks
            .iter()
            .filter(|d| {
                d.table.as_ref().is_some_and(|t| {
                    t.kind == TableKind::Mbr && t.id.as_deref() == Some(id.as_str())
                })
            })
            .collect();
        let fit = |d: &Disk| d.parts.iter().map(|x| entry_part(p, n, x)).max();
        let best = sharing.iter().filter_map(|d| fit(d)).max().unwrap_or(0);
        let on: Vec<&str> = sharing
            .iter()
            .filter(|d| fit(d).unwrap_or(0) == best)
            .map(|d| d.name.as_str())
            .collect();
        if !on.iter().any(|d| self.names.mapping.target_of(d).is_some()) {
            return None;
        }
        let list = on.join(" and ");
        let at = match (on.as_slice(), sig) {
            ([d], 0) => format!("partition {n} of a dos table with a zero signature, as {d} has"),
            (_, 0) => format!("partition {n} of a dos table with a zero signature, as {list} have"),
            ([d], _) => format!("partition {n} of {d}'s dos table"),
            _ => {
                format!("partition {n} of a dos table with the signature {id}, which {list} share")
            }
        };
        let others: Vec<&str> = sharing
            .iter()
            .map(|d| d.name.as_str())
            .filter(|d| !on.contains(d))
            .collect();
        // A logical one first: it would stop the entry with any signature.
        let why = if n > 4 {
            "efibootmgr can't name that partition".to_string()
        } else if sig == 0 {
            "a zero signature doesn't say which disk the firmware is to look on".to_string()
        } else if best == 0 {
            "the dump has no such partition".to_string()
        } else if on.len() > 1 {
            "which of them it names isn't known".to_string()
        } else if others.is_empty() {
            "the dump ties no partition to it".to_string()
        } else {
            format!(
                "its signature is on {} too, so the dump ties no partition to it",
                others.join(" and ")
            )
        };
        Some(format!(
            "UEFI entry {desc:?} ({file}, {at}) isn't recreated: {why}. Unless the restored ESP has a loader at the fallback path (EFI/BOOT), firmware with other NVRAM (a new board, a reset) finds nothing to boot: make the entry by hand after the restore (efibootmgr --create), or install the loader with --removable"
        ))
    }

    /// The source's boot entries on the restored disks, created in reverse
    /// `BootOrder` so that the first ends up first (efibootmgr puts each new
    /// one at the front), each with its optional data.
    pub(crate) fn efi_entries(&mut self) -> Vec<Cmd> {
        let entries = self.layout.arr(&["boot", "efi", "entries"]).to_vec();
        let order = self.boot_order();
        let mut picked: Vec<&Value> = Vec::new();
        for n in &order {
            if let Some(e) = entries
                .iter()
                .find(|e| s(e, "number").as_deref() == Some(n.as_str()))
            {
                picked.push(e);
            }
        }
        // This system's entry first, where the source's first one starts
        // another system's loader with nothing to start (`put_own_first`):
        // made last, so it goes first.
        let first = self.own_first.clone();
        if let Some((e, _)) = &first {
            let n = s(e, "number");
            picked.retain(|p| n.is_none() || s(p, "number") != n);
            picked.insert(0, e);
        }
        // A healed restore (bko-stick-restore: a new disk in place of one
        // the backup's machine had lost): the source's entries name the
        // lost disk's ESP, which no disk of the layout has, and the ESP
        // fstab mounts in its place has none of them.  Each such entry
        // whose loader that ESP holds is made on it (`lost_esp_entry`);
        // never where the source has an entry for it already.
        let lost_to = self.lost_esp_target(&picked);
        // Of one lost ESP only: the PARTUUID of the first such entry in the
        // boot order (the lost disk's entries share it).
        let lost_uuid: Option<String> = lost_to.as_ref().and_then(|to| {
            picked
                .iter()
                .find(|e| self.lost_esp_entry(e, to).is_some())
                .and_then(|e| e.at(&["partition", "uuid"]).and_then(Value::as_str))
                .map(str::to_ascii_lowercase)
        });
        let mut out = Vec::new();
        let proxmox_sd = self.proxmox_systemd_boot_esps();
        // The (disk, partition, loader)s NVRAM's old copies were deleted for
        // already: a second source entry for the same loader (another
        // kernel command line) mustn't delete the first one made.
        let mut deduped: Vec<(String, u32, String)> = Vec::new();
        // The dump's partitions an entry is made for.
        let mut made: Vec<String> = Vec::new();
        for e in picked.into_iter().rev() {
            let desc = s(e, "description").unwrap_or_default();
            let mut lost = lost_to.as_ref().and_then(|to| self.lost_esp_entry(e, to));
            let uuid = e
                .at(&["partition", "uuid"])
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let (Some(to), Some(first)) = (&lost, &lost_uuid) {
                if !uuid.eq_ignore_ascii_case(first) {
                    let file = s(e, "file").unwrap_or_default();
                    self.notes.push(format!("UEFI entry {desc:?} ({file}) names the ESP {uuid}, which no disk of the backup has: not recreated (only the entries of {first}, the first such ESP in the boot order, are made on {to})"));
                    lost = None;
                }
            }
            let (Some(file), Some(part)) = (
                s(e, "file"),
                e.at(&["partition", "device"])
                    .and_then(Value::as_str)
                    .or(lost.as_deref()),
            ) else {
                // An entry on a dos disk being restored whose partition
                // isn't known is said, not dropped unseen: a logical one
                // (efibootmgr makes MBR entries for partitions 1-4 only), or
                // one whose signature names no one disk (zero, or shared by
                // two of the layout's dos disks).
                if let Some(note) = self.untied_dos_entry(e, &desc) {
                    self.notes.push(note);
                }
                continue;
            };
            if let Some(to) = &lost {
                self.notes.push(format!("UEFI entry {desc:?} ({file}) names the ESP {uuid}, which no disk of the backup has: made on {to}, the ESP the stick's heal put on the disk it added (fstab's {}), where grub-install writes that loader", self.grub_efi_written.as_ref().map_or("/boot/efi", |w| w.0.as_str())));
            }
            // proxmox-boot-tool init's bootctl install makes this one (the
            // same partition and file) itself: not made twice.
            if proxmox_sd.iter().any(|d| d == part)
                && file
                    .replace('/', "\\")
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case(&format!(
                        "EFI\\systemd\\{}",
                        self.boot_names().systemd_boot
                    ))
            {
                self.notes.push(format!("UEFI entry {desc:?} ({part}, {file}): proxmox-boot-tool init's bootctl install makes it again; not recreated"));
                continue;
            }
            let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
                d.parts
                    .iter()
                    .find(|p| p.name == part)
                    .map(|p| (d.name.clone(), p.number))
            }) else {
                self.notes.push(format!(
                    "UEFI entry {desc:?} isn't on the layout's disks; not recreated"
                ));
                continue;
            };
            let Some(t) = self.names.mapping.target_of(&disk) else {
                continue;
            };
            let key = (t.to_string(), num, crate::load::efidedupe::norm_path(&file));
            if !deduped.contains(&key) {
                out.push(efi_dedupe(&format!("/dev/{t}"), num, &file));
                deduped.push(key);
            }
            let mut a: Vec<String> = [
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &format!("/dev/{t}"),
                "--part",
                &num.to_string(),
                "--label",
                &desc,
                "--loader",
                &file,
            ]
            .iter()
            .map(ToString::to_string)
            .collect();
            // The entry's optional data (the loader's arguments), as the
            // source had it: UCS-2 text as efibootmgr's --unicode argument,
            // anything else from a file.
            match efi_optional_data(e) {
                Some(OptionalData::Text(text)) => a.extend(["--unicode".to_string(), text]),
                Some(OptionalData::Bytes(b)) => {
                    let num_tok: String = s(e, "number")
                        .unwrap_or_default()
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect();
                    let f = format!("{RUN_DIR}/efi-optional-data-{num_tok}");
                    let qf = shell_quote(&f);
                    let octal: String = b.iter().map(|c| format!("\\{c:03o}")).collect();
                    out.push(Cmd::new(&["sh", "-c", &format!("printf '{octal}' > {qf}")]).why(format!("UEFI entry {desc:?}: its optional data, {} bytes, as the source had it", b.len())));
                    a.extend(["--append-binary-args".to_string(), f]);
                }
                None => {}
            }
            made.push(part.to_string());
            let mut c = Cmd {
                argv: a,
                ..Cmd::default()
            };
            if let Some((f, why)) = &first {
                if std::ptr::eq(e, f) {
                    c = c.why(why.clone());
                }
            }
            out.push(c);
        }
        // The source's entry for its /boot/efi named the missing disk's
        // partition, which the dump can't place (load/espdir.rs).
        if let Some((dev, to, _)) = self.tree_esp_for_boot_efi() {
            if !made.contains(&dev) {
                self.notes.push(format!("no UEFI boot entry is made for {to}, the ESP copy {dev} that takes the place of the missing disk's: the source has none for it. If the firmware doesn't start the restored system by itself, choose that disk in its boot menu"));
            }
        }
        out
    }

    /// The ESP (a partition of the layout's, by its source name) that takes
    /// a lost disk's in a healed restore: the vfat partition fstab mounts
    /// where the boot stage's grub-install writes (`grub_efi_written`), by
    /// a line bko-stick-stacks' healer re-pointed to the disk it added
    /// (`"added_by_heal": true`, beside its `resolves_to`), on a disk
    /// restored onto, when none of PICKED (the source's entries
    /// `efi_entries` makes) names it.  Nothing without that marker: a whole
    /// restore's device-null entries (old installs, other disks, firmware's
    /// "UEFI OS") are left as ever.  Not on a degraded build, whose
    /// /boot/efi resolves to nothing (`tree_esp_for_boot_efi`;
    /// bko-stick-restore makes its entries).  Only where load's boot stage
    /// runs grub-install into a directory of this system's own: a healed
    /// restore of a system load keeps the ESP's loader for (Fedora's and
    /// RHEL's shim, NixOS and Guix, systemd-boot) gets no entry here.
    fn lost_esp_target(&self, picked: &[&Value]) -> Option<String> {
        let (dir, _, _) = self.grub_efi_written.as_ref()?;
        let dir = dir.trim_end_matches('/');
        let part = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find_map(|e| {
                (matches!(s(e, "type").as_deref(), Some("vfat"))
                    && s(e, "file").is_some_and(|f| f.trim_end_matches('/') == dir)
                    && e.get("added_by_heal").and_then(Value::as_bool) == Some(true))
                .then(|| s(e, "resolves_to"))
                .flatten()
            })?;
        let disk = self
            .layout
            .disks
            .iter()
            .find(|d| d.parts.iter().any(|p| p.name == part))?;
        self.names.mapping.target_of(&disk.name)?;
        let named = picked
            .iter()
            .any(|e| e.at(&["partition", "device"]).and_then(Value::as_str) == Some(part.as_str()));
        (!named).then_some(part)
    }

    /// The partition TO (`lost_esp_target`) when E, a source entry, names a
    /// GPT partition on no disk of the layout (its device null, its
    /// PARTUUID none of the layout's) and a loader the boot stage's
    /// grub-install writes on TO: EFI/ID's GRUB, and its shim where that
    /// goes too, ID being this system's own directory.  (So never
    /// Windows's, nor a fallback or another system's loader.)
    fn lost_esp_entry(&self, e: &Value, to: &str) -> Option<String> {
        let norm = crate::load::efidedupe::norm_path;
        if e.at(&["partition", "device"]).is_some_and(|d| !d.is_null())
            || e.at(&["partition", "table"]).and_then(Value::as_str) != Some("gpt")
        {
            return None;
        }
        let uuid = e.at(&["partition", "uuid"]).and_then(Value::as_str)?;
        let on_layout = self.layout.disks.iter().any(|d| {
            d.parts.iter().any(|p| {
                p.uuid
                    .as_deref()
                    .is_some_and(|u| u.eq_ignore_ascii_case(uuid))
            })
        });
        if on_layout {
            return None;
        }
        let path = norm(&s(e, "file")?);
        // EFI\ID\NAME exactly: grub-install writes nothing deeper.
        let parts: Vec<&str> = path.split('\\').collect();
        let [efi, dir, name] = parts[..] else {
            return None;
        };
        if efi != "efi" || dir == "boot" {
            return None;
        }
        let n = self.boot_names();
        let (_, id, shim) = self.grub_efi_written.as_ref()?;
        (dir.eq_ignore_ascii_case(id)
            && !dir.eq_ignore_ascii_case("microsoft")
            && (name.eq_ignore_ascii_case(n.grub) || (*shim && name.eq_ignore_ascii_case(n.shim))))
        .then(|| to.to_string())
    }
}
