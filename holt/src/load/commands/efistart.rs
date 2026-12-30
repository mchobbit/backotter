//! Which loader the firmware starts first, whose it is, and whether it still
//! has something to start after the restore.

use super::Builder;
use super::efidirs::{dir_has, efi_dir_of, esp_entries_same};
use super::format::MADE_BY_ASSEMBLE;
use super::names::s;
use crate::json::Value;
use crate::load::layout::Disk;
use crate::load::shell_quote;

/// What to do when this system, its directory EFI/OWN, doesn't start.
pub(super) fn own_first_fix(own: &str) -> String {
    format!(
        "choose EFI/{own}'s entry in the firmware's boot menu and put it first (efibootmgr --bootorder), or make one (efibootmgr --create --loader)"
    )
}

/// Whose loader a boot entry starts (`Builder::loader_of`).
pub(super) enum Loader<'a> {
    /// This system's.
    Own,
    /// The one in this directory under EFI/, another system's, on this ESP.
    Other(String, &'a Value),
    /// Nobody's that the dump shows.
    Unknown,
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
        let n = self.boot_names();
        let esp = self.grub_esp();
        let files = self
            .layout
            .arr(&["boot", "esps", &esp, "contents", "files"]);
        let fb = files
            .iter()
            .find(|f| s(f, "path").is_some_and(|p| p.eq_ignore_ascii_case(n.fallback)))?;
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let mut other = None;
        for f in files.iter().filter(|f| esp_entries_same(f, fb)) {
            let Some(path) = s(f, "path") else { continue };
            let Some(dir) = efi_dir_of(&path) else {
                continue;
            };
            let low = path.to_ascii_lowercase();
            if !owns.iter().any(|o| o.eq_ignore_ascii_case(&dir)) {
                if low.ends_with(".efi") && other.is_none() {
                    other = Some(path);
                }
            } else if low.ends_with(&shim) || low.ends_with(&grub) {
                return None;
            }
        }
        other
    }

    /// Whose loader the boot entry E starts on the restored machine, by its
    /// partition and path.  OWNS: this system's directories
    /// (`own_efi_dirs`); load writes GRUB to the first, on GRUB's ESP, and,
    /// if WRITTEN, to the fallback there.  Any other file goes by the list of
    /// the entry's own ESP: by its directory, or for one in EFI/BOOT by the
    /// directories that have a byte copy of it.  None: the entry's ESP
    /// doesn't have the file, so the firmware goes on to the next; load
    /// doesn't make the entry again (its partition is on no disk); or a disk
    /// that holds something has no target (the plan is refused), so what is
    /// restored, another system's menu too, isn't known yet.
    pub(super) fn loader_of(
        &self,
        e: &Value,
        owns: &[String],
        written: bool,
    ) -> Option<Loader<'_>> {
        let norm = crate::load::efidedupe::norm_path;
        let path = norm(&s(e, "file")?);
        let part = e.at(&["partition", "device"])?.as_str()?;
        let disks = &self.layout.disks;
        let unmapped = |d: &Disk| d.used && self.names.mapping.target_of(&d.name).is_none();
        let holds = |d: &Disk| d.parts.iter().any(|p| p.name == part);
        if disks.iter().any(unmapped) || !disks.iter().any(holds) {
            return None;
        }
        // (An md array's ESP has its entries on the members.)
        let on = |e: &Value| s(e, "device").is_some_and(|d| d == part || self.sits_on(&d, part, 0));
        let esps = self.layout.arr(&["boot", "esps"]);
        let i = esps.iter().position(on);
        if i.is_some_and(|i| i.to_string() == self.grub_esp())
            && (efi_dir_of(&path).is_some_and(|d| d.eq_ignore_ascii_case(&owns[0]))
                || (written && path == norm(self.boot_names().fallback)))
        {
            return Some(Loader::Own);
        }
        let Some(files) = i.and_then(|i| esps[i].at(&["contents", "files"])?.as_array()) else {
            return Some(Loader::Unknown);
        };
        let dir = |f: &Value| s(f, "path").and_then(|p| efi_dir_of(&p));
        let Some(file) = files
            .iter()
            .find(|f| s(f, "path").is_some_and(|p| norm(&p) == path))
        else {
            // (The list is of EFI/, not of the ESP's other directories.)
            return (!path.starts_with("efi\\")).then_some(Loader::Unknown);
        };
        let mut dirs: Vec<String> = match dir(file) {
            Some(d) => vec![d],
            None => files
                .iter()
                .filter(|f| esp_entries_same(f, file))
                .filter_map(dir)
                .collect(),
        };
        dirs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let own = |d: &String| owns.iter().any(|o| o.eq_ignore_ascii_case(d));
        Some(match &dirs[..] {
            [_, ..] if dirs.iter().all(own) => Loader::Own,
            [d] if self.others_vendor_dir(d) => Loader::Other(d.clone(), &esps[i?]),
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
        let owns = self.own_efi_dirs(other);
        let own = &owns[0];
        let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
        let entries = self.layout_entries();
        let numbered = |n: &str| {
            entries
                .iter()
                .copied()
                .find(|e| s(e, "number").as_deref() == Some(n))
        };
        let order: Vec<&Value> = self
            .boot_order()
            .iter()
            .filter_map(|n| numbered(n))
            .collect();
        let started = self
            .layout
            .str_at(&["boot", "efi", "boot_current"])
            .and_then(numbered);
        let file = |e: &Value| s(e, "file").unwrap_or_default();
        let loader = |e: &Value| self.loader_of(e, &owns, written);
        let others_esp = entries.iter().find_map(|e| match loader(e)? {
            Loader::Other(d, esp) if d.eq_ignore_ascii_case(other) => Some(esp),
            _ => None,
        });

        let which = if started.is_some_and(|e| efi_dir_of(&file(e)).is_some()) {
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
        // (With an entry put first, `put_own_first`'s note says which.)
        if self.own_first.is_none()
            && !order
                .iter()
                .any(|e| efi_dir_of(&file(e)).is_some_and(|d| d.eq_ignore_ascii_case(own)))
        {
            let again = self.started_again(&owns, written);
            let did = again.map(|e| {
                format!(
                    "as the source did, by its entry for {}, made again",
                    file(e)
                )
            });
            let fallback = written.then(|| {
                format!(
                    "by the fallback {}, written with this system's loader",
                    self.boot_names().fallback
                )
            });
            let ways: Vec<String> = did.into_iter().chain(fallback).collect();
            note += &format!(
                "; the source's boot order has no entry for EFI/{own}, and none is made: "
            );
            if !ways.is_empty() {
                note += &format!("this system starts {}; ", ways.join(", or "));
            }
            note += &format!(
                "to start it from EFI/{own}, make one (efibootmgr --create --loader){}",
                self.rescue_hint()
            );
        }
        // (`gazelle_old_grub`'s WARNING says it otherwise.)
        let warned = self.gazelle_old_grub(&owns, written).is_some();
        if let (true, Some(Loader::Other(d, _))) =
            (reformat_grub && !warned, started.and_then(loader))
        {
            note += &format!(
                "; --reformat: EFI/{d}'s loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/{own}'s loader"
            );
        }

        // (Another system's loader first is `put_own_first`'s.)
        let first = order.iter().find_map(|e| Some((file(e), loader(e)?)));
        let unknown = first.and_then(|(f, l)| match l {
            Loader::Unknown => self.menu_not_restored(other, others_esp?).map(|(why, _)| format!("the entry for {f} is the first in the source's boot order that starts anything, and what it starts isn't known; EFI/{other}'s loader may have nothing to start: {why}; if this system doesn't start, {}{}", own_first_fix(own), self.rescue_hint())),
            _ => None,
        });
        self.notes.push(note);
        self.notes.extend(unknown);
    }

    /// The boot entry that started the source, where it is made again and
    /// starts what it did: this system's loader, or another system's whose
    /// menu is as it was (`loader_of`, OWNS and WRITTEN as there).
    fn started_again(&self, owns: &[String], written: bool) -> Option<&Value> {
        let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
        let current = self.layout.str_at(&["boot", "efi", "boot_current"])?;
        let entries = self.layout_entries();
        let e = entries
            .into_iter()
            .find(|e| s(e, "number").as_deref() == Some(current))?;
        (!self.opts.no_nvram
            && !reformat_grub
            && self.boot_order().iter().any(|n| n == current)
            && match self.loader_of(e, owns, written) {
                Some(Loader::Own) => true,
                // (Any --reformat may be of the filesystem that
                // its menu is on, or of one that it starts.)
                Some(Loader::Other(d, esp)) => {
                    self.opts.reformats.is_empty() && self.menu_not_restored(&d, esp).is_none()
                }
                _ => false,
            })
        .then_some(e)
    }

    /// For `VitruvianOS`, after an efibootmgr command that a note gives:
    /// where to run it, and what tells the disk whatever its name is then.
    fn rescue_hint(&self) -> String {
        if !self.is_vitruvian() {
            return String::new();
        }
        let esp = self
            .grub_esp_part()
            .and_then(|(_, p)| p.uuid.as_deref())
            .map(|u| format!("; disk names can change: the ESP is the partition with PARTUUID {u}, by lsblk -o NAME,PARTUUID"))
            .unwrap_or_default();
        format!(
            ", in the rescue system before restarting (VitruvianOS is installed without efibootmgr{esp})"
        )
    }

    /// The boot entry load would make for this system's own loader,
    /// EFI/OWN's shim (GRUB with no shim there) on GRUB's ESP, labelled OWN
    /// as grub-install labels it; its loader; and the command that makes it,
    /// first in the boot order.  None: GRUB's ESP is no partition of the
    /// layout's disks (an md array).
    fn own_entry(&self, own: &str) -> Option<(Value, String, String)> {
        let (disk, p) = self.grub_esp_part()?;
        let (part, num) = (&p.name, p.number);
        let names = self.boot_names();
        let shim = dir_has(self.grub_esp_files(), own, &format!("/{}", names.shim));
        let img = if shim { names.shim } else { names.grub };
        let path = format!("\\EFI\\{own}\\{img}");
        let str = |x: &str| Value::Str(x.to_string());
        let made = Value::Obj(vec![
            ("description".into(), str(own)),
            ("file".into(), str(&path)),
            (
                "partition".into(),
                Value::Obj(vec![("device".into(), str(part))]),
            ),
        ]);
        let target = self
            .names
            .mapping
            .target_of(&disk.name)
            .unwrap_or(&disk.name);
        let cmd = format!(
            "efibootmgr --create --disk /dev/{target} --part {num} --label {own} --loader {}",
            shell_quote(&path)
        );
        Some((made, path, cmd))
    }

    /// Whose the fallback loader on GRUB's ESP is, as `loader_of` has it for
    /// a boot entry that names it.  None: there is none, or that ESP is no
    /// partition of the layout's.
    pub(super) fn fallback_loader(&self, owns: &[String], written: bool) -> Option<Loader<'_>> {
        let esps = self.layout.arr(&["boot", "esps"]);
        let part = s(esps.get(self.grub_esp().parse::<usize>().ok()?)?, "device")?;
        let entry = Value::Obj(vec![
            ("file".into(), Value::Str(self.boot_names().fallback.into())),
            (
                "partition".into(),
                Value::Obj(vec![("device".into(), Value::Str(part))]),
            ),
        ]);
        self.loader_of(&entry, owns, written)
    }

    /// What becomes of the fallback loader, which load doesn't write, for the
    /// notes on `VitruvianOS`, MX and antiX, their directories OWNS.
    pub(super) fn fallback_kept(&self, owns: &[String]) -> String {
        let fb = self.boot_names().fallback;
        let there = self
            .grub_esp_files()
            .iter()
            .any(|f| s(f, "path").is_some_and(|p| p.eq_ignore_ascii_case(fb)));
        if !there {
            return format!("the dump lists no fallback loader, {fb}, on the ESP");
        }
        match self.fallback_loader(owns, false) {
            Some(Loader::Other(d, esp)) => {
                let menu = self
                    .menu_not_restored(&d, esp)
                    .map(|(why, _)| format!(", and {why}"));
                format!(
                    "the fallback {fb} is left as restored: it is a copy of EFI/{d}'s loader, {}{}",
                    self.whose_dir(&d),
                    menu.unwrap_or_default()
                )
            }
            _ if !self.opts.reformats.is_empty() && self.reformat_reaches_grub() => format!(
                "the fallback {fb} is left as restored: whose it is isn't known, and if it is this system's old GRUB it reads /boot only as the old filesystem type"
            ),
            _ => format!(
                "the fallback {fb} is left as restored: whose it is isn't known (this system's old GRUB, or another system's)"
            ),
        }
    }

    /// How to make a boot entry for EFI/OWN's loader after the restore.
    pub(super) fn own_entry_fix(&self, own: &str) -> String {
        let fix = match self.own_entry(own) {
            Some((_, _, cmd)) => {
                format!("make an entry for EFI/{own}'s loader, which goes first ({cmd})")
            }
            None => own_first_fix(own),
        };
        fix + &self.rescue_hint()
    }

    /// The WARNING where no entry that is made starts this system, its
    /// directories OWNS, nor, by WHY, does the fallback.
    pub(super) fn may_not_start(&self, owns: &[String], why: &str) -> String {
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
    /// directory (PASSED_OVER) a WARNING says what to do, as before.
    ///
    /// For `VitruvianOS`, whose installer makes no boot entry, also where no
    /// entry in `BootOrder` starts anything and the fallback, which the
    /// firmware starts then, is such a loader.  This part isn't from the
    /// user's decision above (docs/design/vitruvian.md).  Where it is only a
    /// "may", `vitruvian_start` warns.
    pub(super) fn put_own_first(
        &mut self,
        owns: &[String],
        written: bool,
        passed_over: bool,
    ) -> Option<String> {
        let own = &owns[0];
        let entries = self.layout_entries();
        let numbered = |n: &str| {
            entries
                .iter()
                .copied()
                .find(|e| s(e, "number").as_deref() == Some(n))
        };
        let order: Vec<&Value> = self
            .boot_order()
            .iter()
            .filter_map(|n| numbered(n))
            .collect();
        let file = |e: &Value| s(e, "file").unwrap_or_default();
        let loader = |e: &Value| self.loader_of(e, owns, written);
        let first = order.iter().find_map(|e| Some((Some(file(e)), loader(e)?)));
        let first = first.or_else(|| {
            let l = self
                .fallback_loader(owns, written)
                .filter(|_| self.is_vitruvian());
            Some((None, l?))
        });
        let (by, other, (why, known)) = first.and_then(|(by, l)| match l {
            Loader::Other(d, esp) => Some((by, d.clone(), self.menu_not_restored(&d, esp)?)),
            _ => None,
        })?;
        let is_first = match &by {
            Some(by) => format!(
                "EFI/{other}'s loader is the first in the source's boot order that starts anything, by the entry for {by}"
            ),
            None => format!(
                "nothing in the source's boot order starts anything, so the firmware starts the fallback {}, a copy of EFI/{other}'s loader",
                self.boot_names().fallback
            ),
        };
        let head = format!(
            "{is_first}, and {why}: it can stop there with nothing to start, and not go on to this system's"
        );
        if !known {
            let passed_over = passed_over && !self.is_vitruvian();
            return passed_over.then(|| format!("WARNING: {head}: {}", own_first_fix(own)));
        }
        let is_own = |e: &&Value| matches!(loader(e), Some(Loader::Own));
        let mine = order
            .iter()
            .copied()
            .find(is_own)
            .or_else(|| entries.iter().copied().find(is_own));
        let (entry, what, how) = if let Some(e) = mine {
            let what = format!(
                "this system's entry for {} ({:?})",
                file(e),
                s(e, "description").unwrap_or_default()
            );
            (
                e.clone(),
                what,
                "put it first (efibootmgr --bootorder)".to_string(),
            )
        } else {
            let Some((made, path, cmd)) = self.own_entry(own) else {
                return Some(format!(
                    "WARNING: {head}: {}{}",
                    own_first_fix(own),
                    self.rescue_hint()
                ));
            };
            let how = format!("make one, which goes first ({cmd}){}", self.rescue_hint());
            (
                made,
                format!("a new entry for EFI/{own}'s loader, {path}, labelled {own:?}"),
                how,
            )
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
        let note = format!(
            "{head}, so {what} is made first, the source's others after it in their order, EFI/{other}'s files left as they are{but}"
        );
        // DECISION(own-boot-entry-first): where the first boot entry would stop at another system's
        // GRUB prompt, this system's goes first. Alternative: keep the source's order.
        // User, 2026-12-15.
        self.own_first = Some((entry, format!("{what}, first: {head}")));
        Some(note)
    }

    /// Why EFI/OTHER's loader on ESP, another system's, may find no menu or
    /// system on the restored disks: the filesystem it reads is made empty,
    /// the other system having been mounted nowhere, so not in the backup.
    /// EFI/debian's grub.cfg says which one (`debian_grub_stub`); of any
    /// other loader, each one made empty (or LUKS container that was closed)
    /// may be it.  With whether it is known (by that grub.cfg) or a "may".
    pub(super) fn menu_not_restored(&self, other: &str, esp: &Value) -> Option<(String, bool)> {
        let leaves = self.leaves();
        let ty = |c: &Value| s(c, "type").unwrap_or_default();
        let stub: Vec<&str> = esp
            .at(&["contents", "debian_grub_stub", "search_uuids"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|_| other.eq_ignore_ascii_case("debian"))
            .filter_map(Value::as_str)
            .collect();
        let searched = |c: &Value| {
            s(c, "uuid").is_some_and(|u| stub.iter().any(|x| x.eq_ignore_ascii_case(&u)))
        };
        // (A pool's UUID is written another way in grub.cfg.)
        if !stub.is_empty()
            && !leaves
                .iter()
                .any(|(_, c)| searched(c) || ty(c) == "zfs_member")
        {
            return Some((
                format!(
                    "its menu is on the filesystem {}, which load doesn't make",
                    stub.join(", ")
                ),
                true,
            ));
        }
        let empty: Vec<String> = leaves
            .iter()
            .filter(|(n, c)| match ty(c).as_str() {
                "swap" | "vfat" | "msdos" => false,
                "crypto_LUKS" => !self
                    .layout
                    .arr(&["storage", "dm_devices"])
                    .iter()
                    .filter_map(|d| s(d, "name"))
                    .any(|d| self.sits_on(&d, n, 0)),
                t if MADE_BY_ASSEMBLE.contains(&t) => false,
                _ => !self.has_files(n, c),
            })
            .filter(|(_, c)| stub.is_empty() || searched(c))
            .map(|(n, c)| format!("{n} ({})", ty(c)))
            .collect();
        if empty.is_empty() {
            return None;
        }
        let what = if stub.is_empty() {
            "its menu or system may have been on"
        } else {
            "its menu was on"
        };
        Some((
            format!(
                "{what} {}, made empty: not mounted when the dump was made, so not in the backup",
                empty.join(", ")
            ),
            !stub.is_empty(),
        ))
    }

    /// The source's `BootOrder`.
    pub(super) fn boot_order(&self) -> Vec<String> {
        self.layout
            .arr(&["boot", "efi", "boot_order"])
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    /// The source's boot entries on the layout's own disks.
    pub(super) fn layout_entries(&self) -> Vec<&Value> {
        let on_layout = |e: &&Value| {
            e.at(&["partition", "device"])
                .and_then(Value::as_str)
                .is_some_and(|part| {
                    self.layout
                        .disks
                        .iter()
                        .any(|d| d.parts.iter().any(|p| p.name == part))
                })
        };
        self.layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .filter(on_layout)
            .collect()
    }

    /// Whether --reformat makes again the filesystem GRUB reads /boot from:
    /// fstab's /boot, else its /, by the device each resolves to.  Yes when
    /// the layout doesn't say.
    pub(super) fn reformat_reaches_grub(&self) -> bool {
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let on = |m: &str| {
            fstab
                .iter()
                .find(|e| s(e, "file").as_deref() == Some(m))
                .and_then(|e| s(e, "resolves_to"))
        };
        let grub = on("/boot").or_else(|| on("/"));
        self.opts
            .reformats
            .iter()
            .any(|(m, _)| match (&grub, on(m)) {
                (Some(g), Some(d)) => *g == d,
                _ => true,
            })
    }
}
