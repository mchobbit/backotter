//! Which loader the firmware starts first, whose it is, and whether it still
//! has something to start after the restore.

use super::Builder;
use super::efidirs::{dir_has, efi_dir_of, esp_entries_same};
use super::format::MADE_BY_ASSEMBLE;
use crate::json::{Obj, Value};
use crate::load::efidedupe::norm_path;
use crate::load::layout::Disk;
use crate::load::shell_quote;

/// What to do when this system, its directory EFI/OWN, doesn't start.
pub(super) fn own_first_fix(own: &str) -> String {
    format!(
        "choose EFI/{own}'s entry in the firmware's boot menu and put it first (efibootmgr --bootorder), or make one (efibootmgr --create --loader)"
    )
}

/// Whose loader a boot entry starts (`Builder::loader_of`).
pub(in crate::load) enum Loader<'a> {
    /// This system's.
    Own,
    /// The one in this directory under EFI/, another system's, on this ESP.
    Other(String, &'a Value),
    /// Nobody's that the dump shows.
    Unknown,
}

/// A boot entry that load would make for this system's own loader.
struct NewEntry {
    /// As the dump has the source's.
    entry: Value,
    /// Its loader.
    path: String,
    /// What makes it, first in the boot order.
    command: String,
}

/// The entry that goes first in the boot order.
struct OwnEntry {
    entry: Value,
    /// What it is, for a note.
    what: String,
    /// How to have it by hand.
    how: String,
}

/// A boot entry, as the dump has them, that starts FILE on the partition
/// DEVICE, with a LABEL or without.
fn entry_for(label: Option<&str>, file: &str, device: &str) -> Value {
    let partition = Obj::new().set("device", device).build();
    Obj::new()
        .set_some("description", label)
        .set("file", file)
        .set("partition", partition)
        .build()
}

/// A load option's bytes (`crate::efi::parse_load_option`) for an entry LABEL
/// that passes TEXT to its loader: its device path, which `entry_for` has
/// otherwise, is the end node alone.
fn load_option_of(label: &str, text: &str) -> Vec<u8> {
    let ucs2 = |t: &str| t.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let (label, text): (Vec<u8>, Vec<u8>) = (ucs2(label), ucs2(text));
    let (active_and_length, end) = ([1, 0, 0, 0, 4, 0], [0x7f, 0xff, 4, 0]);
    [&active_and_length[..], &label, &[0, 0], &end, &text].concat()
}

/// The path of the loader that ENTRY starts.
fn file_of(entry: &Value) -> &str {
    entry.get_str("file").unwrap_or_default()
}

/// Whether FILE, of an ESP's list in the dump, is the one at PATH there.
fn is_at(file: &Value, path: &str) -> bool {
    file.get_str("path")
        .is_some_and(|p| p.eq_ignore_ascii_case(path))
}

/// FILE, in a directory of its own under EFI/; for one in EFI/BOOT, its byte
/// copies in such a directory, by FILES, its ESP's list.
fn copies_of<'v>(file: &'v Value, files: &'v [Value]) -> Vec<&'v Value> {
    let in_dir = |f: &Value| f.get_str("path").and_then(efi_dir_of).is_some();
    if in_dir(file) {
        return vec![file];
    }
    let copies = files.iter().filter(|f| esp_entries_same(f, file));
    copies.filter(|f| in_dir(f)).collect()
}

/// The directories under EFI/ of COPIES (`copies_of`).
fn dirs_of(copies: &[&Value]) -> Vec<String> {
    let dirs = copies.iter().filter_map(|f| f.get_str("path"));
    let mut dirs: Vec<String> = dirs.filter_map(efi_dir_of).collect();
    dirs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    dirs
}

impl Builder<'_> {
    /// The loader, as the dump's ESP inventory spells its path, of another
    /// system that the fallback loader (EFI/BOOT/BOOTX64.EFI) of GRUB's ESP
    /// (`grub_esp`, which grub-install writes) is a byte copy of: an EFI
    /// binary in a directory under EFI/ other than BOOT and OWNS, this
    /// system's (`own_efi_dirs`): EFI/debian's shim, Windows's
    /// EFI/Microsoft/Boot/bootmgfw.efi.  None when the fallback is (also) a
    /// copy of a shim or GRUB in one of OWNS; when it is a copy of nothing
    /// found, whose is not known; and when there is none.  Boot entries
    /// don't matter: they say what the firmware tries first, not whose the
    /// fallback is.
    pub(super) fn others_fallback(&self, owns: &[String]) -> Option<String> {
        // autorewritten
        let names = self.boot_names();
        let (shim, grub) = (format!("/{}", names.shim), format!("/{}", names.grub));
        let files = self.grub_esp_files();
        let fallback = files.iter().find(|f| is_at(f, names.fallback))?;
        let copied = files.iter().filter(|f| esp_entries_same(f, fallback));
        let mut other = None;
        for path in copied.filter_map(|f| f.get_str("path")) {
            let Some(dir) = efi_dir_of(path) else {
                continue;
            };
            let low = path.to_ascii_lowercase();
            if owns.iter().any(|o| o.eq_ignore_ascii_case(&dir)) {
                if low.ends_with(&shim) || low.ends_with(&grub) {
                    return None;
                }
            } else if low.ends_with(".efi") {
                other = other.or(Some(path));
            }
        }
        other.map(str::to_string)
    }

    /// Whose loader the boot entry E starts on the restored machine, by its
    /// partition and path.  OWNS: this system's directories
    /// (`own_efi_dirs`); load writes GRUB to the first, on GRUB's ESP (but
    /// not where `soplos_loader_kept`), and, if WRITTEN, to the fallback
    /// there.  Any other file goes by the list of
    /// the entry's own ESP: by its directory, or for one in EFI/BOOT by the
    /// directories that have a byte copy of it (and for a loader of Soplos's
    /// that load doesn't write, by `soplos_starts`).  None: the entry's ESP
    /// doesn't have the file, so the firmware goes on to the next; load
    /// doesn't make the entry again (its partition is on no disk); or a disk
    /// that holds something has no target (the plan is refused), so what is
    /// restored, another system's menu too, isn't known yet.
    pub(in crate::load) fn loader_of(
        &self,
        e: &Value,
        owns: &[String],
        written: bool,
    ) -> Option<Loader<'_>> {
        // autorewritten
        let path = norm_path(e.get_str("file")?);
        let part = e.str_at(&["partition", "device"])?;
        let disks = &self.layout.disks;
        let unmapped = |d: &Disk| d.used && self.names.mapping.target_of(&d.name).is_none();
        if disks.iter().any(unmapped) || !self.is_on_layout(part) {
            return None;
        }
        // (An md array's ESP has its entries on the members.)
        let is_on = |dev: &str| dev == part || self.sits_on(dev, part, 0);
        let esps = self.layout.arr(&["boot", "esps"]);
        let at = esps
            .iter()
            .position(|esp| esp.get_str("device").is_some_and(is_on));
        let Some(at) = at else {
            return Some(Loader::Unknown);
        };
        if at.to_string() == self.grub_esp() {
            let in_own = efi_dir_of(&path).is_some_and(|d| d.eq_ignore_ascii_case(&owns[0]));
            let is_written = in_own && !self.soplos_loader_kept();
            if is_written || (written && path == norm_path(self.boot_names().fallback)) {
                return Some(Loader::Own);
            }
        }
        let esp = &esps[at];
        let files = esp.at(&["contents", "files"]).and_then(Value::as_array);
        let Some(files) = files else {
            return Some(Loader::Unknown);
        };
        let is_it = |f: &&Value| f.get_str("path").is_some_and(|p| norm_path(p) == path);
        let Some(file) = files.iter().find(is_it) else {
            // (The list is of EFI/, not of the ESP's other directories.)
            return (!path.starts_with("efi\\")).then_some(Loader::Unknown);
        };
        let is_own = |d: &String| owns.iter().any(|o| o.eq_ignore_ascii_case(d));
        let copies = copies_of(file, files);
        let starts = self.soplos_starts(e, at, file, &copies)?;
        Some(match &dirs_of(&copies)[..] {
            [] => Loader::Unknown,
            dirs if starts && dirs.iter().all(is_own) => Loader::Own,
            [dir] if self.others_vendor_dir(dir) => Loader::Other(dir.clone(), esp),
            _ => Loader::Unknown,
        })
    }

    /// The plan's notes where GRUB goes to this system's own directory and
    /// not to EFI/OTHER, which the first boot entry that names a directory
    /// names and which is another system's (`others_vendor_dir`): what is
    /// known to start this system when no entry names its directory; with a
    /// --reformat of GRUB's filesystem, what the menu that started the
    /// source can't be counted on for; and what the first entry that starts
    /// something starts (`loader_of`, WRITTEN as there), when that is another
    /// system's loader whose menu isn't in the backup (`menu_not_restored`),
    /// or isn't known and EFI/OTHER's menu isn't.
    pub(super) fn note_entry_passed_over(&mut self, other: &str, written: bool) {
        // autorewritten
        let owns = self.own_efi_dirs(other);
        let own = &owns[0];
        let started = self.current_entry();
        let mut entries = self.layout_entries().into_iter();
        let others_esp = entries.find_map(|e| match self.loader_of(e, &owns, written)? {
            Loader::Other(dir, esp) if dir.eq_ignore_ascii_case(other) => Some(esp),
            _ => None,
        });
        let which = if started.is_some_and(|e| efi_dir_of(file_of(e)).is_some()) {
            "the boot entry that started the source"
        } else {
            "the source's first boot entry that names a directory"
        };
        let mut note = format!(
            "GRUB is written to EFI/{own}, this system's own directory: {which} names EFI/{other}, {}",
            self.whose_dir(other)
        );
        if others_esp.is_some() {
            note += ", whose loader is left as restored";
        }
        note += &self.no_entry_for_own(&owns, written).unwrap_or_default();
        // (`gazelle_old_grub`'s WARNING says it otherwise.)
        if self.reformat_reaches_grub()
            && self.gazelle_old_grub(&owns, written).is_none()
            && let Some(Loader::Other(dir, _)) =
                started.and_then(|e| self.loader_of(e, &owns, written))
        {
            note += &format!(
                "; --reformat: EFI/{dir}'s loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/{own}'s loader"
            );
        }
        // (Another system's loader first is `put_own_first`'s.)
        let unknown = match (self.first_to_start(&owns, written), others_esp) {
            (Some((file, Loader::Unknown)), Some(esp)) => {
                self.menu_not_restored(other, esp).map(|(why, _)| format!("the entry for {file} is the first in the source's boot order that starts anything, and what it starts isn't known; EFI/{other}'s loader may have nothing to start: {why}; if this system doesn't start, {}{}", own_first_fix(own), self.rescue_hint()))
            }
            _ => None,
        };
        self.notes.push(note);
        self.notes.extend(unknown);
    }

    /// For `note_entry_passed_over`: how this system starts, where the
    /// source's boot order has no entry for its directory, OWNS' first.
    fn no_entry_for_own(&self, owns: &[String], written: bool) -> Option<String> {
        // autorewritten
        let own = &owns[0];
        let names_own =
            |e: &&Value| efi_dir_of(file_of(e)).is_some_and(|d| d.eq_ignore_ascii_case(own));
        // (With an entry put first, `put_own_first`'s note says which.)
        if self.own_first.is_some() || self.entries_in_boot_order().iter().any(names_own) {
            return None;
        }
        let mut ways = Vec::new();
        if let Some(entry) = self.started_again(owns, written) {
            ways.push(format!(
                "as the source did, by its entry for {}, made again",
                file_of(entry)
            ));
        }
        if written {
            ways.push(format!(
                "by the fallback {}, written with this system's loader",
                self.boot_names().fallback
            ));
        }
        let starts = if ways.is_empty() {
            String::new()
        } else {
            format!("this system starts {}; ", ways.join(", or "))
        };
        Some(format!(
            "; the source's boot order has no entry for EFI/{own}, and none is made: {starts}to start it from EFI/{own}, make one (efibootmgr --create --loader){}",
            self.rescue_hint()
        ))
    }

    /// The first boot entry in the source's `BootOrder` that starts anything
    /// (`loader_of`, OWNS and WRITTEN as there): its file and loader.
    fn first_to_start(&self, owns: &[String], written: bool) -> Option<(String, Loader<'_>)> {
        let mut entries = self.entries_in_boot_order().into_iter();
        entries.find_map(|e| Some((file_of(e).to_string(), self.loader_of(e, owns, written)?)))
    }

    /// The source's boot entry number N, where it is on the layout's disks.
    fn entry_numbered(&self, n: &str) -> Option<&Value> {
        let mut entries = self.layout_entries().into_iter();
        entries.find(|e| e.get_str("number") == Some(n))
    }

    /// The entry that started the source.
    fn current_entry(&self) -> Option<&Value> {
        self.entry_numbered(self.layout.str_at(&["boot", "efi", "boot_current"])?)
    }

    fn entries_in_boot_order(&self) -> Vec<&Value> {
        let order = self.boot_order();
        order
            .iter()
            .filter_map(|n| self.entry_numbered(n))
            .collect()
    }

    /// The boot entry that started the source, where it is made again and
    /// starts what it did: this system's loader, or another system's whose
    /// menu is as it was (`loader_of`, OWNS and WRITTEN as there).
    fn started_again(&self, owns: &[String], written: bool) -> Option<&Value> {
        // autorewritten
        let entry = self.current_entry()?;
        let number = entry.get_str("number")?;
        let made_again = !self.opts.no_nvram && self.boot_order().iter().any(|n| n == number);
        if !made_again || self.reformat_reaches_grub() {
            return None;
        }
        let as_it_was = match self.loader_of(entry, owns, written)? {
            Loader::Own => true,
            // (Any --reformat may be of the filesystem that
            // its menu is on, or of one that it starts.)
            Loader::Other(dir, esp) => {
                self.opts.reformats.is_empty() && self.menu_not_restored(&dir, esp).is_none()
            }
            Loader::Unknown => false,
        };
        as_it_was.then_some(entry)
    }

    /// For `VitruvianOS`, after an efibootmgr command that a note gives:
    /// where to run it, and what tells the disk whatever its name is then.
    fn rescue_hint(&self) -> String {
        // autorewritten
        if !self.is_vitruvian() {
            return String::new();
        }
        let part = self.grub_esp_part();
        let esp = part
            .and_then(|(_, p)| p.uuid.as_deref())
            .map(|u| format!("; disk names can change: the ESP is the partition with PARTUUID {u}, by lsblk -o NAME,PARTUUID"))
            .unwrap_or_default();
        format!(
            ", in the rescue system before restarting (VitruvianOS is installed without efibootmgr{esp})"
        )
    }

    /// The boot entry load would make for this system's own loader,
    /// EFI/OWN's shim (GRUB with no shim there) on GRUB's ESP, labelled OWN
    /// as grub-install labels it.  For Soplos's other two loaders, theirs
    /// (`soplos_loader_file`); where shim starts systemd-boot, that is in the
    /// entry's optional data, as Debian's systemd-boot.postinst writes it
    /// (without it shim looks for a GRUB).  None: GRUB's ESP is no partition
    /// of the layout's disks (an md array), or hasn't that file.
    fn own_entry(&self, own: &str) -> Option<NewEntry> {
        // autorewritten
        let (disk, part) = self.grub_esp_part()?;
        let names = self.boot_names();
        let has = |file: &str| {
            let end = format!("/{}", file.to_ascii_lowercase());
            dir_has(self.grub_esp_files(), own, &end)
        };
        let image = match self.soplos_loader_file(own) {
            Some(kept) if !has(kept) => return None,
            Some(kept) => kept,
            None if has(names.shim) => names.shim,
            None => names.grub,
        };
        let path = format!("\\EFI\\{own}\\{image}");

        let mapping = self.names.mapping;
        let target = mapping.target_of(&disk.name).unwrap_or(&disk.name);
        let mut command = format!(
            "efibootmgr --create --disk /dev/{target} --part {} --label {own} --loader {}",
            part.number,
            shell_quote(&path)
        );
        let mut entry = entry_for(Some(own), &path, &part.name);
        if let Some(next) = self.soplos_shim_starts(own) {
            // (As a dumped entry has it: `efi_optional_data`.)
            let option = crate::bytes::hex(&load_option_of(own, &next));
            entry.put("optional_data_bytes", 2 * next.encode_utf16().count());
            entry.put("load_option_hex", option);
            command += &format!(" --unicode {}", shell_quote(&next));
        }
        Some(NewEntry {
            entry,
            path,
            command,
        })
    }

    /// Whose the fallback loader on GRUB's ESP is, as `loader_of` has it for
    /// a boot entry that names it.  None: there is none, or that ESP is no
    /// partition of the layout's.
    pub(in crate::load) fn fallback_loader(
        &self,
        owns: &[String],
        written: bool,
    ) -> Option<Loader<'_>> {
        let esp = ["boot", "esps", &self.grub_esp(), "device"];
        let part = self.layout.str_at(&esp)?;
        let entry = entry_for(None, self.boot_names().fallback, part);
        self.loader_of(&entry, owns, written)
    }

    /// What becomes of the fallback loader, which load doesn't write, for the
    /// notes on `VitruvianOS`, MX and antiX, their directories OWNS.
    pub(super) fn fallback_kept(&self, owns: &[String]) -> String {
        // autorewritten
        let fallback = self.boot_names().fallback;
        if !self.grub_esp_files().iter().any(|f| is_at(f, fallback)) {
            return format!("the dump lists no fallback loader, {fallback}, on the ESP");
        }
        let whose = if let Some(Loader::Other(dir, esp)) = self.fallback_loader(owns, false) {
            let menu = self.menu_not_restored(&dir, esp);
            format!(
                "it is a copy of EFI/{dir}'s loader, {}{}",
                self.whose_dir(&dir),
                menu.map(|(why, _)| format!(", and {why}"))
                    .unwrap_or_default()
            )
        } else if self.reformat_reaches_grub() {
            "whose it is isn't known, and if it is this system's old GRUB it reads /boot only as the old filesystem type".into()
        } else {
            "whose it is isn't known (this system's old GRUB, or another system's)".into()
        };
        format!("the fallback {fallback} is left as restored: {whose}")
    }

    /// How to make a boot entry for EFI/OWN's loader after the restore: the
    /// command (`own_entry`), else in general.
    pub(in crate::load) fn own_entry_fix(&self, own: &str) -> String {
        let fix = match (self.own_entry(own), self.soplos_shim_starts(own)) {
            (Some(NewEntry { command, .. }), _) => {
                format!("make an entry for EFI/{own}'s loader, which goes first ({command})")
            }
            (None, Some(next)) => format!(
                "{}, for shim with --unicode {}",
                own_first_fix(own),
                shell_quote(&next)
            ),
            (None, None) => own_first_fix(own),
        };
        fix + &self.rescue_hint()
    }

    /// The WARNING where no entry that is made starts this system, its
    /// directories OWNS, nor, by WHY, does the fallback.
    pub(super) fn may_not_start(&self, owns: &[String], why: &str) -> String {
        // autoreviewed: original kept
        let own = &owns[0];
        let none = if self.opts.no_nvram {
            "--no-nvram: no boot entry is made".to_string()
        } else {
            format!(
                "no boot entry that starts EFI/{own}'s loader is made, the source's boot order having none"
            )
        };
        format!(
            "WARNING: this system may not start by itself on the restored machine: {none}, and {why}. After the restore, {}",
            self.own_entry_fix(own)
        )
    }

    /// Where the first boot entry in the source's `BootOrder` that starts
    /// anything (`loader_of`, OWNS and WRITTEN as there) starts another
    /// system's loader whose menu or system isn't in the backup
    /// (`menu_not_restored`), the restored machine stops there: Debian's
    /// GRUB at its prompt, its root made empty, not going on to the next
    /// entry (booted on Chopin, docs/design/sparky.md).  Then this system's
    /// own entry is made first (user, 2026-12-15): the source's first one
    /// that starts this system's loader, in `BootOrder` or not, else a new
    /// one for EFI/OWNS[0]'s shim (GRUB with no shim there) on GRUB's ESP,
    /// labelled OWNS[0], as grub-install labels it.  The source's others
    /// are made again after it, in their order, the other system's files
    /// left as they are (`efi_entries`).  The note that says so, returned;
    /// with --no-nvram nothing is made, and it says what would be first and
    /// how to make it so.  Nothing changes, and nothing is said, when the
    /// first one's loader isn't known or is this system's, or a disk that
    /// holds something has no target (`loader_of`).  With nowhere to make
    /// a new entry (GRUB's ESP no partition of the layout's disks: an md
    /// array), only a WARNING.  Nor where it is only a "may" (no grub.cfg
    /// of Debian's that says which filesystem its menu is on): the order is
    /// the source's, and where an entry was passed over for GRUB's
    /// directory (`PASSED_OVER`) a WARNING says what to do, as before.
    ///
    /// For `VitruvianOS`, whose installer makes no boot entry, also where no
    /// entry in `BootOrder` starts anything and the fallback, which the
    /// firmware starts then, is such a loader.  This part isn't from the
    /// user's decision above (docs/design/vitruvian.md).  Where it is only a
    /// "may", `vitruvian_start` warns.
    pub(in crate::load) fn put_own_first(
        &mut self,
        owns: &[String],
        written: bool,
        passed_over: bool,
    ) -> Option<String> {
        // autorewritten
        let own = &owns[0];
        let (by, loader) = match self.first_to_start(owns, written) {
            Some((file, loader)) => (Some(file), loader),
            None if self.is_vitruvian() => (None, self.fallback_loader(owns, written)?),
            None => return None,
        };
        let Loader::Other(other, esp) = loader else {
            return None;
        };
        let (why, known) = self.menu_not_restored(&other, esp)?;
        let is_first = match by {
            Some(file) => format!(
                "EFI/{other}'s loader is the first in the source's boot order that starts anything, by the entry for {file}"
            ),
            None => format!(
                "nothing in the source's boot order starts anything, so the firmware starts the fallback {}, a copy of EFI/{other}'s loader",
                self.boot_names().fallback
            ),
        };
        let head = format!(
            "{is_first}, and {why}: it can stop there with nothing to start, and not go on to this system's"
        );
        let fix = self.own_first_or_kept_fix(own);
        if !known {
            return (passed_over && !self.is_vitruvian())
                .then(|| format!("WARNING: {head}: {fix}"));
        }
        let Some(OwnEntry { entry, what, how }) = self.entry_to_put_first(owns, written) else {
            return Some(format!("WARNING: {head}: {fix}{}", self.rescue_hint()));
        };
        if self.opts.no_nvram {
            return Some(format!(
                "--no-nvram: no boot entry is made. With the source's: {head}; load would make {what} first, the source's others after it in their order: {how}"
            ));
        }
        let but = if other.eq_ignore_ascii_case("debian") && self.gazelle_stub_note(own).is_some() {
            ", but for its grub.cfg"
        } else {
            ""
        };
        // DECISION(own-boot-entry-first): where the first boot entry would stop at another system's
        // GRUB prompt, this system's goes first. Alternative: keep the source's order.
        // User, 2026-12-15.
        self.own_first = Some((entry, format!("{what}, first: {head}")));
        Some(format!(
            "{head}, so {what} is made first, the source's others after it in their order, EFI/{other}'s files left as they are{but}"
        ))
    }

    /// `own_first_fix`; where Soplos's loader is kept, `own_entry_fix`: another
    /// machine's NVRAM has no entry to put first.
    fn own_first_or_kept_fix(&self, own: &str) -> String {
        if self.soplos_loader_kept() {
            self.own_entry_fix(own)
        } else {
            own_first_fix(own)
        }
    }

    /// The entry of this system's that `put_own_first` puts first.  None:
    /// there is none, and nowhere to make one.
    fn entry_to_put_first(&self, owns: &[String], written: bool) -> Option<OwnEntry> {
        // autorewritten
        let own = &owns[0];
        let in_order = self.entries_in_boot_order().into_iter();
        let sources = in_order
            .chain(self.layout_entries())
            .find(|e| matches!(self.loader_of(e, owns, written), Some(Loader::Own)));
        if let Some(entry) = sources {
            return Some(OwnEntry {
                entry: entry.clone(),
                what: format!(
                    "this system's entry for {} ({:?})",
                    file_of(entry),
                    entry.get_str("description").unwrap_or_default()
                ),
                how: if self.soplos_loader_kept() {
                    self.own_entry_fix(own)
                } else {
                    "put it first (efibootmgr --bootorder)".to_string()
                },
            });
        }
        let NewEntry {
            entry,
            path,
            command,
        } = self.own_entry(own)?;
        Some(OwnEntry {
            entry,
            what: format!("a new entry for EFI/{own}'s loader, {path}, labelled {own:?}"),
            how: format!(
                "make one, which goes first ({command}){}",
                self.rescue_hint()
            ),
        })
    }

    /// Why EFI/OTHER's loader on ESP, another system's, may find no menu or
    /// system on the restored disks: the filesystem it reads is made empty,
    /// the other system having been mounted nowhere, so not in the backup.
    /// EFI/debian's grub.cfg says which one (`debian_grub_stub`); of any
    /// other loader, each one made empty (or LUKS container that was closed)
    /// may be it.  With whether it is known (by that grub.cfg) or a "may".
    pub(in crate::load) fn menu_not_restored(
        &self,
        other: &str,
        esp: &Value,
    ) -> Option<(String, bool)> {
        // autorewritten
        let searched: Vec<&str> = if other.eq_ignore_ascii_case("debian") {
            let uuids = esp.arr_at(&["contents", "debian_grub_stub", "search_uuids"]);
            uuids.iter().filter_map(Value::as_str).collect()
        } else {
            Vec::new()
        };
        let known = !searched.is_empty();
        let is_searched = |c: &Value| {
            let uuid = c.get_str("uuid");
            uuid.is_some_and(|u| searched.iter().any(|x| x.eq_ignore_ascii_case(u)))
        };
        let leaves = self.leaves();
        // (A pool's UUID is written another way in grub.cfg.)
        let may_be_it = |c: &Value| is_searched(c) || c.get_str("type") == Some("zfs_member");
        if known && !leaves.iter().any(|(_, c)| may_be_it(c)) {
            let uuids = searched.join(", ");
            let why = format!("its menu is on the filesystem {uuids}, which load doesn't make");
            return Some((why, true));
        }
        let empty: Vec<String> = leaves
            .iter()
            .filter(|(n, c)| self.is_made_empty(n, c) && (!known || is_searched(c)))
            .map(|(n, c)| format!("{n} ({})", c.get_str("type").unwrap_or_default()))
            .collect();
        if empty.is_empty() {
            return None;
        }
        let what = if known {
            "its menu was on"
        } else {
            "its menu or system may have been on"
        };
        let why = format!(
            "{what} {}, made empty: not mounted when the dump was made, so not in the backup",
            empty.join(", ")
        );
        Some((why, known))
    }

    /// Whether load makes CONTENT, on the source's DEVICE, with nothing in it
    /// that the source had: a LUKS container that was closed too.
    fn is_made_empty(&self, device: &str, content: &Value) -> bool {
        // autorewritten
        match content.get_str("type").unwrap_or_default() {
            "swap" | "vfat" | "msdos" => false,
            "crypto_LUKS" => {
                let dms = self.layout.arr(&["storage", "dm_devices"]).iter();
                let mut names = dms.filter_map(|d| d.get_str("name"));
                !names.any(|name| self.sits_on(name, device, 0))
            }
            ty => !MADE_BY_ASSEMBLE.contains(&ty) && !self.has_files(device, content),
        }
    }

    /// The source's `BootOrder`.
    pub(in crate::load) fn boot_order(&self) -> Vec<String> {
        let order = self.layout.arr(&["boot", "efi", "boot_order"]).iter();
        order
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    }

    /// The source's boot entries on the layout's own disks.
    pub(in crate::load) fn layout_entries(&self) -> Vec<&Value> {
        let entries = self.layout.arr(&["boot", "efi", "entries"]).iter();
        entries
            .filter(|e| {
                e.str_at(&["partition", "device"])
                    .is_some_and(|part| self.is_on_layout(part))
            })
            .collect()
    }

    /// Whether PART is a partition of the layout's disks.
    fn is_on_layout(&self, part: &str) -> bool {
        let mut parts = self.layout.disks.iter().flat_map(|d| &d.parts);
        parts.any(|p| p.name == part)
    }

    /// Whether --reformat makes again the filesystem GRUB reads /boot from:
    /// fstab's /boot, else its /, by the device each resolves to.  Yes when
    /// the layout doesn't say; no without a --reformat.
    pub(super) fn reformat_reaches_grub(&self) -> bool {
        // autorewritten
        let device_at = |dir: &str| {
            let mut lines = self.layout.arr(&["storage", "fstab"]).iter();
            let line = lines.find(|e| e.get_str("file") == Some(dir))?;
            line.get_str("resolves_to")
        };
        let grubs = device_at("/boot").or_else(|| device_at("/"));
        let mut reformats = self.opts.reformats.iter();
        reformats.any(|(dir, _)| match (grubs, device_at(dir)) {
            (Some(grubs), Some(made)) => grubs == made,
            _ => true,
        })
    }
}
