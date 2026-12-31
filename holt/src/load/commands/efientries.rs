//! The firmware's boot entries (`efibootmgr`) made again.

use super::Builder;
use super::cmd::Cmd;
use super::names::num;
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
    // autorewritten
    let given = |key: &str| num(p, key).filter(|&v| v != 0);
    let (start, sectors) = (given("start_lba"), given("sectors"));
    let says_where = start.is_some() || sectors.is_some();
    let is_there = says_where
        && start.is_none_or(|v| v == x.start_lba)
        && sectors.is_none_or(|v| v == x.sectors);
    let is_numbered = u64::from(x.number) == n;
    let is_logical = n > 4;
    match (is_there, is_numbered) {
        (true, true) => 2,
        (true, false) if is_logical => 2,
        (false, true) if !is_logical || !says_where => 1,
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
/// (`optional_data_bytes` of `load_option_hex`): None when it has none, or the
/// dump doesn't hold it whole (`lost_optional_data`): a digit of it is wrong,
/// or it doesn't start where the load option has it.  A wrong digit before it
/// does no harm.
pub(crate) fn efi_optional_data(e: &Value) -> Option<OptionalData> {
    // autorewritten
    let len = num(e, "optional_data_bytes").filter(|&n| n > 0)? as usize;
    let hex = e.get_str("load_option_hex")?.to_ascii_lowercase();
    let bytes: Vec<Option<u8>> = hex.as_bytes().chunks(2).map(hex_byte).collect();
    // (0xff for an unread byte: it ends no description.)
    let option: Vec<u8> = bytes.iter().map(|b| b.unwrap_or(0xff)).collect();
    if crate::efi::parse_load_option(&option)?.optional_data != len {
        return None;
    }
    let tail = bytes[bytes.len() - len..].iter().copied();
    let data = tail.collect::<Option<Vec<u8>>>()?;
    Some(match ucs2_text(&data) {
        Some(text) => OptionalData::Text(text),
        None => OptionalData::Bytes(data),
    })
}

/// The byte that DIGITS, two hex digits, are.
fn hex_byte(digits: &[u8]) -> Option<u8> {
    let digits = std::str::from_utf8(digits).ok()?;
    crate::ovlorigin::unhex(digits)?.first().copied()
}

/// DATA as UCS-2 text without its final NULs; None when it isn't text.
fn ucs2_text(data: &[u8]) -> Option<String> {
    // autorewritten
    if data.len() % 2 != 0 {
        return None;
    }
    let units = data.chunks_exact(2);
    let mut units: Vec<u16> = units.map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    let text = String::from_utf16(&units).ok()?;
    (!text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
}

/// The ESP of a disk that a healed restore added for a lost one.
struct HealedEsp {
    /// It, by its source name (`Builder::lost_esp_target`).
    part: String,
    /// The PARTUUID of the lost one that it stands for.
    lost_uuid: String,
}

/// A boot entry to make.
struct NewEntry {
    label: String,
    /// The loader's path.
    file: String,
    /// Its ESP, by the source's name, and where that is restored.
    part: String,
    disk: String,
    number: u32,
}

impl<'a> Builder<'a> {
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
        // autorewritten
        let p = e.get("partition")?;
        if p.get_str("table") != Some("dos") {
            return None;
        }
        let file = e.get_str("file")?;
        let n = num(p, "number")?;
        let signature = u32::from_str_radix(p.get_str("uuid")?, 16).ok()?;
        let id = format!("0x{signature:08x}");
        let has_it = |d: &&Disk| {
            let table = d.table.as_ref();
            table.is_some_and(|t| t.kind == TableKind::Mbr && t.id.as_deref() == Some(id.as_str()))
        };
        let sharing: Vec<&Disk> = self.layout.disks.iter().filter(has_it).collect();
        let fit = |d: &Disk| d.parts.iter().map(|x| entry_part(p, n, x)).max();
        let best = sharing.iter().filter_map(|d| fit(d)).max().unwrap_or(0);
        let is_best = |d: &&Disk| fit(d).unwrap_or(0) == best;
        let (on, others): (Vec<&Disk>, Vec<&Disk>) = sharing.into_iter().partition(is_best);
        if !on
            .iter()
            .any(|d| self.names.mapping.target_of(&d.name).is_some())
        {
            return None;
        }
        let list = |disks: &[&Disk]| {
            let names: Vec<&str> = disks.iter().map(|d| d.name.as_str()).collect();
            names.join(" and ")
        };
        let disks = list(&on);
        let at = match (on.len(), signature) {
            (1, 0) => format!("a dos table with a zero signature, as {disks} has"),
            (_, 0) => format!("a dos table with a zero signature, as {disks} have"),
            (1, _) => format!("{disks}'s dos table"),
            _ => format!("a dos table with the signature {id}, which {disks} share"),
        };
        // A logical one first: it would stop the entry with any signature.
        let why = if n > 4 {
            "efibootmgr can't name that partition".to_string()
        } else if signature == 0 {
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
                list(&others)
            )
        };
        Some(format!(
            "UEFI entry {desc:?} ({file}, partition {n} of {at}) isn't recreated: {why}. Unless the restored ESP has a loader at the fallback path (EFI/BOOT), firmware with other NVRAM (a new board, a reset) finds nothing to boot: make the entry by hand after the restore (efibootmgr --create), or install the loader with --removable"
        ))
    }

    /// The source's boot entries on the restored disks, created in reverse
    /// `BootOrder` so that the first ends up first (efibootmgr puts each new
    /// one at the front), each with its optional data.
    pub(crate) fn efi_entries(&mut self) -> Vec<Cmd> {
        // autorewritten
        let first = self.own_first.clone();
        let picked = self.entries_to_make(first.as_ref().map(|(e, _)| e));
        let healed = self.healed_esp(&picked);
        let mut out = Vec::new();
        // The (disk, partition, loader)s NVRAM's old copies were deleted for
        // already: a second source entry for the same loader (another
        // kernel command line) mustn't delete the first one made.
        let mut deduped: Vec<(String, u32, String)> = Vec::new();
        // The dump's partitions an entry is made for.
        let mut made: Vec<String> = Vec::new();
        for e in picked.into_iter().rev() {
            let Some(new) = self.new_entry(e, healed.as_ref()) else {
                continue;
            };
            let loader = crate::load::efidedupe::norm_path(&new.file);
            let key = (new.disk.clone(), new.number, loader);
            if !deduped.contains(&key) {
                out.push(efi_dedupe(&new.disk, new.number, &new.file));
                deduped.push(key);
            }
            self.notes.extend(lost_optional_data(e, &new));
            let (write_data, data_args) = optional_data_args(e, &new.label);
            out.extend(write_data);
            let mut argv: Vec<String> = [
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &new.disk,
                "--part",
                &new.number.to_string(),
                "--label",
                &new.label,
                "--loader",
                &new.file,
            ]
            .map(str::to_string)
            .to_vec();
            argv.extend(data_args);
            let create = Cmd::new(&argv);
            out.push(match &first {
                Some((own, why)) if std::ptr::eq(e, own) => create.why(why.clone()),
                _ => create,
            });
            made.push(new.part);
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

    /// The source's boot entries in its `BootOrder`; FIRST, this system's, ahead of
    /// them, where the source's first one starts another system's loader with
    /// nothing to start (`put_own_first`): made last, so it goes first (the list is
    /// walked backwards).
    fn entries_to_make<'e>(&self, first: Option<&'e Value>) -> Vec<&'e Value>
    where
        'a: 'e,
    {
        // autorewritten
        let entries = self.layout.arr(&["boot", "efi", "entries"]);
        let order = self.boot_order();
        let numbered = |n: &String| entries.iter().find(|e| e.get_str("number") == Some(n));
        let mut picked: Vec<&'e Value> = order.iter().filter_map(numbered).collect();
        if let Some(first) = first {
            let number = first.get_str("number");
            picked.retain(|e| number.is_none() || e.get_str("number") != number);
            picked.insert(0, first);
        }
        picked
    }

    /// The entry to make for the source's E; None: none, with a note where that
    /// needs saying.
    fn new_entry(&mut self, e: &Value, healed: Option<&HealedEsp>) -> Option<NewEntry> {
        // autorewritten
        let label = e.get_str("description").unwrap_or_default().to_string();
        let file = e.get_str("file")?.to_string();
        let part = match e.str_at(&["partition", "device"]) {
            Some(part) => part.to_string(),
            None => self.part_not_named(e, &label, healed)?,
        };
        // proxmox-boot-tool init's bootctl install makes this one (the
        // same partition and file) itself: not made twice.
        let bootctls = format!("EFI\\systemd\\{}", self.boot_names().systemd_boot);
        let path = file.replace('/', "\\");
        if path
            .trim_start_matches('\\')
            .eq_ignore_ascii_case(&bootctls)
            && self.proxmox_systemd_boot_esps().contains(&part)
        {
            self.notes.push(format!("UEFI entry {label:?} ({part}, {file}): proxmox-boot-tool init's bootctl install makes it again; not recreated"));
            return None;
        }
        let mut parts = self
            .layout
            .disks
            .iter()
            .flat_map(|d| d.parts.iter().map(move |p| (d, p)));
        let Some((disk, p)) = parts.find(|(_, p)| p.name == part) else {
            self.notes.push(format!(
                "UEFI entry {label:?} isn't on the layout's disks; not recreated"
            ));
            return None;
        };
        let target = self.names.mapping.target_of(&disk.name)?;
        Some(NewEntry {
            label,
            file,
            part,
            disk: format!("/dev/{target}"),
            number: p.number,
        })
    }

    /// The partition for E, a source entry that names none of the dump's: the
    /// HEALED ESP, for one of the lost ESP it stands for.  Of that one lost ESP
    /// only.
    ///
    /// An entry on a dos disk being restored whose partition isn't known is said,
    /// not dropped unseen: a logical one (efibootmgr makes MBR entries for
    /// partitions 1-4 only), or one whose signature names no one disk (zero, or
    /// shared by two of the layout's dos disks).
    fn part_not_named(
        &mut self,
        e: &Value,
        label: &str,
        healed: Option<&HealedEsp>,
    ) -> Option<String> {
        // autorewritten
        let Some(HealedEsp { part, lost_uuid }) = healed.filter(|_| self.is_on_lost_esp(e)) else {
            let note = self.untied_dos_entry(e, label);
            self.notes.extend(note);
            return None;
        };
        let file = e.get_str("file").unwrap_or_default();
        let uuid = e.str_at(&["partition", "uuid"]).unwrap_or_default();
        if !uuid.eq_ignore_ascii_case(lost_uuid) {
            self.notes.push(format!("UEFI entry {label:?} ({file}) names the ESP {uuid}, which no disk of the backup has: not recreated (only the entries of {lost_uuid}, the first such ESP in the boot order, are made on {part})"));
            return None;
        }
        let written = self.grub_efi_written.as_ref();
        let mounted_at = written.map_or("/boot/efi", |w| w.0.as_str());
        self.notes.push(format!("UEFI entry {label:?} ({file}) names the ESP {uuid}, which no disk of the backup has: made on {part}, the ESP the stick's heal put on the disk it added (fstab's {mounted_at}), where grub-install writes that loader"));
        Some(part.clone())
    }

    /// For a healed restore (bko-stick-restore: a new disk in place of one the
    /// backup's machine had lost): the source's entries name the lost disk's ESP,
    /// which no disk of the layout has, and the ESP fstab mounts in its place has
    /// none of them.  Each such entry whose loader that ESP holds
    /// (`is_on_lost_esp`) is made on it; never where the source has an entry for
    /// it already.  The lost ESP is that of the first such entry of PICKED, in the
    /// boot order (the lost disk's entries share its PARTUUID).
    fn healed_esp(&self, picked: &[&Value]) -> Option<HealedEsp> {
        let part = self.lost_esp_target(picked)?;
        let lost = picked.iter().find(|e| self.is_on_lost_esp(e))?;
        let lost_uuid = lost.str_at(&["partition", "uuid"])?.to_ascii_lowercase();
        Some(HealedEsp { part, lost_uuid })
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
        // autorewritten
        let (dir, _, _) = self.grub_efi_written.as_ref()?;
        let dir = dir.trim_end_matches('/');
        let is_healed = |e: &&Value| {
            let file = e.get_str("file").map(|f| f.trim_end_matches('/'));
            e.get_str("type") == Some("vfat")
                && file == Some(dir)
                && e.get_bool("added_by_heal") == Some(true)
        };
        let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
        let part = lines.find_map(|e| Some(e).filter(is_healed)?.get_str("resolves_to"))?;
        let mut disks = self.layout.disks.iter();
        let disk = disks.find(|d| d.parts.iter().any(|p| p.name == part))?;
        self.names.mapping.target_of(&disk.name)?;
        let mut named = picked.iter().map(|e| e.str_at(&["partition", "device"]));
        (!named.any(|n| n == Some(part))).then(|| part.to_string())
    }

    /// Whether E, a source entry, names a
    /// GPT partition on no disk of the layout (its device null, its
    /// PARTUUID none of the layout's) and a loader the boot stage's
    /// grub-install writes: EFI/ID's GRUB, and its shim where that
    /// goes too, ID being this system's own directory.  (So never
    /// Windows's, nor a fallback or another system's loader.)
    fn is_on_lost_esp(&self, e: &Value) -> bool {
        // autorewritten
        let partition = |key: &str| e.at(&["partition", key]).filter(|v| !v.is_null());
        let text = |key: &str| partition(key).and_then(Value::as_str);
        let (Some((_, id, with_shim)), Some(uuid), Some(file)) =
            (&self.grub_efi_written, text("uuid"), e.get_str("file"))
        else {
            return false;
        };
        let mut parts = self.layout.disks.iter().flat_map(|d| &d.parts);
        let is_it = |its: &str| its.eq_ignore_ascii_case(uuid);
        if partition("device").is_some()
            || text("table") != Some("gpt")
            || parts.any(|p| p.uuid.as_deref().is_some_and(is_it))
        {
            return false;
        }
        // EFI\ID\NAME exactly: grub-install writes nothing deeper.
        let path = crate::load::efidedupe::norm_path(file);
        let ["efi", dir, name] = path.split('\\').collect::<Vec<_>>()[..] else {
            return false;
        };
        let names = self.boot_names();
        let is_grub = name.eq_ignore_ascii_case(names.grub);
        let is_shim = *with_shim && name.eq_ignore_ascii_case(names.shim);
        !matches!(dir, "boot" | "microsoft") && dir.eq_ignore_ascii_case(id) && (is_grub || is_shim)
    }
}

/// The note that the source's entry E had optional data which the dump doesn't
/// hold whole, so that NEW, the entry made for it, has none.
fn lost_optional_data(e: &Value, new: &NewEntry) -> Option<String> {
    // autorewritten
    let bytes = num(e, "optional_data_bytes").filter(|&n| n > 0)?;
    if efi_optional_data(e).is_some() {
        return None;
    }
    let NewEntry { label, file, .. } = new;
    Some(format!(
        "UEFI entry {label:?} ({file}): the source's had {bytes} bytes of optional data (its loader's arguments), which the dump doesn't hold whole (it is damaged, or was made before bko-holt recorded them): made without them. If the loader needs them, as a kernel that the firmware starts itself needs its command line, make the entry again by hand after the restore (efibootmgr --create, with --unicode)"
    ))
}

/// efibootmgr's arguments for the optional data of the source's entry E (the
/// loader's arguments), as the source had it: UCS-2 text as --unicode's, anything
/// else from a file, which the step returned writes.  LABEL: the entry's.
fn optional_data_args(e: &Value, label: &str) -> (Option<Cmd>, Vec<String>) {
    // autorewritten
    let data = match efi_optional_data(e) {
        None => return (None, Vec::new()),
        Some(OptionalData::Text(text)) => return (None, vec!["--unicode".into(), text]),
        Some(OptionalData::Bytes(data)) => data,
    };
    let mut number = e.get_str("number").unwrap_or_default().to_string();
    number.retain(|c| c.is_ascii_alphanumeric());
    let file = format!("{RUN_DIR}/efi-optional-data-{number}");
    let octal: String = data.iter().map(|c| format!("\\{c:03o}")).collect();
    let script = format!("printf '{octal}' > {}", shell_quote(&file));
    let write = Cmd::new(&["sh", "-c", &script]).why(format!(
        "UEFI entry {label:?}: its optional data, {} bytes, as the source had it",
        data.len()
    ));
    (Some(write), vec!["--append-binary-args".into(), file])
}
