//! load's side of `crate::lukskeys`: the key slots that a LUKS container's
//! key files had on the source, given back from the dump's record of which
//! file opened which slot; what the passphrase's slot beside them costs; and
//! the note on the keyslots that don't come back.
//!
//! Where crypttab (or `OpenRC`'s dmcrypt) names the key file, the record
//! (`content.crypttab_key_file`) gives its slot's number and cost
//! (`Builder::tabbed_key`).
//!
//! Where crypttab gives the container no key, the record
//! (`content.key_files`) says which files opened it all the same:
//! Calamares's luksbootkeyfile puts `/crypto_keyfile.bin` in key slot 1,
//! beside the passphrase's, while crypttab's key field may say `none` (Linux
//! Lite 8.2; docs/design/linuxlite.md "The key file's key slot").  One file
//! gets its slot back (`Builder::untabbed_key`): one of these, or the one
//! that the initramfs opens the container with (`Builder::encrypt_hook_key`),
//! which is mkinitcpio's encrypt hook's (pearOS) or, on openmamba and
//! `MocaccinoOS` alone, the one that dracut's `install_items` carries
//! (docs/design/mocaccino.md).
//!
//! Such a container is made with --key-file's key, or else with a temporary
//! key, beside which assemble asks for a new passphrase.  The boot stage adds
//! the restored file's slot, with one luksAddKey, and removes the temporary
//! key, if there is one.  Where a recorded file, or dracut's, isn't a plain
//! file in the restored tree, it gets no slot: the boot step warns and goes
//! on.
//!
//! The key file goes back in the slot it had, so the other keys keep out of
//! it (`slots_around`).  Its slot costs what the source's did
//! (`Builder::recorded_cost`), and so does the passphrase's, which for LUKS2
//! isn't read from a slot known to be a key file's while another is left
//! (`Builder::passphrase_cost_view`, `Builder::past_key_file`).

use super::codes::{Note, NoteCode};
use super::commands::{
    Builder, HookKey, kept_header_requirements, luks_passphrase_keyslot, luks2_keyslot_cost,
    restorable_key_file,
};
use super::shell_quote;
use crate::json::Value;
use crate::lukskeys::{normal_path, slots_of, token_slots, too_cheap};
use std::collections::BTreeSet;

/// A key file to give a key slot of its own in a container crypttab gives
/// no key: the initramfs's, or one the dump recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UntabbedKey {
    /// The file's path in the restored tree.
    pub path: String,
    /// The initramfs opens the container with it: mkinitcpio's encrypt hook
    /// names it (FILES=), or dracut's `install_items` carries it
    /// (`boot.initramfs.dracut_key`).  `Builder::untabbed_origin` words it.
    pub hook: bool,
    /// The dump recorded it opening the container (`content.key_files`).
    pub recorded: bool,
    /// The source's key slot it opened, as recorded.
    pub slot: Option<u64>,
    /// luksAddKey's options for the source's PBKDF cost of that slot.
    pub cost: Vec<String>,
}

impl UntabbedKey {
    /// luksAddKey's options for the key file's slot (each with its space
    /// before it): its number, then its cost.
    pub(crate) fn add_options(&self) -> String {
        let number = self.slot.map(|n| format!("--key-slot={n}"));
        let mut text = String::new();
        for option in number.iter().chain(&self.cost) {
            text.push(' ');
            text.push_str(&shell_quote(option));
        }
        text
    }

    /// What the plan says of where it comes from, but for dracut's file
    /// (`Builder::untabbed_origin`).
    pub(crate) fn origin(&self) -> String {
        // autorewritten
        if self.hook {
            return "mkinitcpio's FILES=, which its encrypt hook opens it with".to_string();
        }
        let opened = match self.slot {
            Some(n) => format!("key slot {n}"),
            None => "container".to_string(),
        };
        format!(
            "which opened the source's {opened} though crypttab doesn't name it, as the dump found"
        )
    }
}

/// What load does with a container crypttab gives no key.
pub(crate) enum Untabbed {
    /// The key file's slot is added.
    Add(UntabbedKey),
    /// None is, and the plan says why.
    Note(String),
}

/// A LUKS container assemble makes anew, for `lost_keyslot_notes`.
#[derive(Debug, Clone)]
pub(crate) struct MadeAnew {
    /// Its source name (dm-0).
    pub name: String,
    /// The name it's opened as.
    pub open_as: String,
    /// What messages call the device it's on.
    pub called: String,
    /// The passphrase whose keyslot stays in it, as the note calls it:
    /// --key-file's, or the one asked for.
    pub passphrase: Option<&'static str>,
    /// GRUB reads /boot through it (`grub_reads_boot_through`): the
    /// passphrase's keyslot is PBKDF2 always.
    pub grub: bool,
    /// A note says already that crypttab's key file gets no keyslot (a link
    /// the restored boot can't read).
    pub link_said: bool,
    /// Crypttab names a key file for it.
    pub tabbed: bool,
    /// Where crypttab names none: the recorded slot, if known, of the key
    /// file that gets one (`untabbed_key`).
    pub slot: Option<u64>,
}

/// Where the other keys go while a key file's slot N, of a LUKS container
/// with MAX slots, waits for it: (luksFormat's `--key-slot`, the new
/// passphrase's), None where cryptsetup's own choice will do.
///
/// Made with --key-file's key (GIVEN), the container gets no new passphrase:
/// that key takes the lowest slot but N, said only when it isn't 0,
/// luksFormat's own choice.  Made with the temporary key, that one takes the
/// highest but N and the passphrase the lowest of the rest, so that the slots
/// are the source's once the temporary key is gone.  Where N is unknown (the
/// dump's cryptsetup didn't say) there is no slot to keep out of, and the key
/// file then takes the lowest free one, as luksAddKey did on the source.
pub(crate) fn slots_around(n: Option<u64>, max: u64, given: bool) -> (Option<u64>, Option<u64>) {
    if given {
        let lowest = (0..max).find(|&slot| Some(slot) != n);
        return (lowest.filter(|&slot| slot != 0), None);
    }
    let temporary = (0..max).rev().find(|&slot| Some(slot) != n);
    let passphrase = (0..max).find(|&slot| Some(slot) != n && Some(slot) != temporary);
    (temporary, passphrase)
}

/// One checked entry of `content.key_files`.
struct Recorded {
    path: String,
    /// The key slot it opened; None where the dump's cryptsetup didn't say.
    slot: Option<u64>,
    /// LUKS1: that slot's PBKDF2 iterations, which the dump read from the
    /// header.
    iterations: Option<u64>,
}

impl Recorded {
    /// The entry E of a LUKS VERSION content whose tokens hold the slots
    /// HELD, or why it is left out.  Its file has to be one the restore
    /// brings back, written plainly, and its slot, where it gives one, one
    /// that the version has and no token holds.
    fn checked(e: &Value, version: &str, held: &[u64]) -> Result<Self, String> {
        // autorewritten
        let Some(k) = e.get_str("key_file") else {
            return Err("an entry of the dump's key_files for it names no key file (a damaged dump): left out".to_string());
        };
        if !restorable_key_file(k) || !normal_path(k) {
            return Err(format!(
                "the dump found {k:?} opening it, which isn't a file the restore brings back (an absolute path in the restored tree, written plainly): no keyslot of it is added"
            ));
        }
        let slot = match e.get("slot") {
            None | Some(Value::Null) => None,
            Some(v) => {
                let Some(n) = v.as_u64().filter(|&n| n < slots_of(version)) else {
                    return Err(format!(
                        "the dump found {k} opening its key slot {}, which LUKS{version} hasn't (a damaged dump): no keyslot of it is added",
                        v.compact()
                    ));
                };
                if held.contains(&n) {
                    return Err(format!(
                        "the dump found {k} opening its key slot {n}, which a token holds (a damaged dump): no keyslot of it is added"
                    ));
                }
                Some(n)
            }
        };
        Ok(Self {
            path: k.to_string(),
            slot,
            iterations: iterations_in(e, "iterations"),
        })
    }
}

/// The LUKS version of the content C, "2" where the dump doesn't say.
fn version_of(c: &Value) -> &str {
    c.get_str("version").unwrap_or("2")
}

/// The number of KEYSLOT, an entry of a LUKS2 content's `keyslots`.
fn id_of(keyslot: &Value) -> Option<u64> {
    keyslot.get_u64_lenient("id")
}

/// The LUKS2 content C's keyslot N.
fn keyslot(c: &Value, n: u64) -> Option<&Value> {
    c.arr_at(&["keyslots"]).iter().find(|k| id_of(k) == Some(n))
}

/// The PBKDF2 iterations that E, the record of a key file, has as FIELD, if
/// cryptsetup takes as many: it makes no keyslot with fewer than 1000, and
/// LUKS1's header has 32 bits for them.
fn iterations_in(e: &Value, field: &str) -> Option<u64> {
    e.get_u64(field)
        .filter(|i| (1000..=u64::from(u32::MAX)).contains(i))
}

/// luksAddKey's options for the cost of a LUKS1 slot, all PBKDF2.
fn luks1_cost(iterations: Option<u64>) -> Vec<String> {
    let option = iterations.map(|i| format!("--pbkdf-force-iterations={i}"));
    option.into_iter().collect()
}

impl Builder<'_> {
    /// The LUKS content under the container NAME.
    fn luks_content(&self, name: &str) -> Option<&Value> {
        self.layout.content(self.layout.slaves(name).first()?)
    }

    /// The key files that the dump found opening the container NAME
    /// (`content.key_files`), and a note, on `open_as`, for each entry left
    /// out: a damaged one (`Recorded::checked`), and the second of two files
    /// with the same key (a copy of one), which open the same slot.  Of those
    /// PREFER, the initramfs's file, stays, else the first.  Files whose slot
    /// isn't known all stay.  A path's second entry is left out without a
    /// note.  Empty for a dump without the field.
    fn recorded_key_files(
        &self,
        name: &str,
        open_as: &str,
        prefer: Option<&str>,
    ) -> (Vec<Recorded>, Vec<String>) {
        // autorewritten
        let mut files: Vec<Recorded> = Vec::new();
        let mut notes = Vec::new();
        let Some(c) = self.luks_content(name) else {
            return (files, notes);
        };
        let list = match c.get("key_files") {
            None => return (files, notes),
            Some(Value::Arr(list)) => list,
            Some(_) => {
                notes.push(format!("{open_as}: the dump's key_files for it isn't a list (a damaged dump): no key file's slot is added"));
                return (files, notes);
            }
        };
        let held = token_slots(c);
        for e in list {
            let mut file = match Recorded::checked(e, version_of(c), &held) {
                Ok(file) => file,
                Err(why) => {
                    notes.push(format!("{open_as}: {why}"));
                    continue;
                }
            };
            if files.iter().any(|f| f.path == file.path) {
                continue;
            }
            if let Some(n) = file.slot
                && let Some(same) = files.iter_mut().find(|f| f.slot == Some(n))
            {
                if prefer == Some(file.path.as_str()) {
                    std::mem::swap(same, &mut file);
                }
                notes.push(format!("{open_as}: the dump found {} opening key slot {n}, the same key as {}: it gets no slot of its own", file.path, same.path));
            } else {
                files.push(file);
            }
        }
        (files, notes)
    }

    /// luksAddKey's options for the source's PBKDF cost of R's key slot in
    /// the container NAME: LUKS1, the iterations recorded with it; LUKS2, what
    /// the header has of its keyslot (`content.keyslots`), the KDF, then
    /// PBKDF2's hash and iterations, or argon2's memory, threads and time.
    /// Without what the dump doesn't give: cryptsetup's benchmark decides that
    /// then.
    fn recorded_cost(&self, name: &str, r: &Recorded) -> Vec<String> {
        // autorewritten
        let (Some(c), Some(n)) = (self.luks_content(name), r.slot) else {
            return vec![];
        };
        if version_of(c) == "1" {
            return luks1_cost(r.iterations);
        }
        let Some(ks) = keyslot(c, n) else {
            return vec![];
        };
        let number = |option: &str, field: &str| {
            let v = ks.get_u64_lenient(field).filter(|&v| v > 0)?;
            Some(format!("{option}={v}"))
        };
        let options = match ks.get_str("kdf") {
            Some("pbkdf2") => {
                let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'-';
                let hash = ks.get_str("kdf_hash");
                let hash = hash.filter(|h| !h.is_empty() && h.bytes().all(plain));
                vec![
                    Some("--pbkdf=pbkdf2".to_string()),
                    hash.map(|h| format!("--hash={h}")),
                    number("--pbkdf-force-iterations", "kdf_iterations"),
                ]
            }
            Some(argon2 @ ("argon2i" | "argon2id")) => vec![
                Some(format!("--pbkdf={argon2}")),
                number("--pbkdf-memory", "kdf_memory"),
                number("--pbkdf-parallel", "kdf_cpus"),
                number("--pbkdf-force-iterations", "kdf_time"),
            ],
            _ => vec![],
        };
        options.into_iter().flatten().collect()
    }

    /// The key slot and luksAddKey's cost options for the key file K that
    /// crypttab (or `OpenRC`'s dmcrypt, where crypttab gives it none) opens the
    /// LUKS container NAME with, as the dump found them
    /// (`content.crypttab_key_file`).  None, and so `key_file_keyslot_cost`'s
    /// rule, without that record or its cost, or with one of another file, of
    /// a slot the header hasn't or a token holds, or not of crypttab's own
    /// `key-slot=` (PIN).
    ///
    /// The slot is None where it isn't luksAddKey's to say: with PIN, which
    /// is said already, and where --key-file's key (GIVEN) made the
    /// container in the one slot the source had, or may have had.
    pub(crate) fn tabbed_key(
        &self,
        name: &str,
        k: &str,
        pin: Option<u64>,
        given: bool,
    ) -> Option<(Option<u64>, Vec<String>)> {
        // autorewritten
        let c = self.luks_content(name)?;
        let e = c
            .get("crypttab_key_file")
            .filter(|e| e.get_str("key_file") == Some(k))?;
        // DECISION(key-file-slot-as-source): the keyslot of crypttab's or dmcrypt's key file comes
        // back with its own number and cost. Alternative: cryptsetup's choice of number, and the
        // cheapest slot's cost. User, 2026-12-15.
        let slot = e.get_u64("slot").filter(|&n| n < slots_of(version_of(c)))?;
        if token_slots(c).contains(&slot) || pin.is_some_and(|p| p != slot) {
            return None;
        }
        // LUKS2's as `key_file_keyslot_cost` words it, the hash with it.
        let cost = match keyslot(c, slot) {
            Some(ks) => luks2_keyslot_cost(c, ks),
            None if version_of(c) == "1" => luks1_cost(iterations_in(e, "iterations")),
            None => return None,
        };
        if !cost
            .iter()
            .any(|o| o.starts_with("--pbkdf-force-iterations="))
        {
            return None;
        }
        let alone = given && self.source_open_keyslots(name).is_none_or(|n| n < 2);
        Some(((pin.is_none() && !alone).then_some(slot), cost))
    }

    /// `found_key` of the key file that `OpenRC`'s dmcrypt
    /// (`storage.dmcrypt`), not crypttab, opens the LUKS container NAME with
    /// (opened as `open_as`, its UUID `uuid`).
    pub(crate) fn dmcrypt_key(
        &self,
        name: &str,
        open_as: &str,
        uuid: Option<&str>,
    ) -> Option<(u64, Option<u64>)> {
        let e = self.layout.dmcrypt_entry(open_as, uuid)?;
        self.found_key(name, e.get_str("key_file")?)
    }

    /// The same for the key file crypttab gives it.  None too where its key
    /// field names a key in the kernel's keyring (`keyctl_key`), and where its
    /// `key-slot=` (PIN) names another slot than the record.
    pub(crate) fn crypttab_key(
        &self,
        name: &str,
        open_as: &str,
        uuid: Option<&str>,
        pin: Option<u64>,
    ) -> Option<(u64, Option<u64>)> {
        // autorewritten
        let e = self.layout.crypttab_entry(open_as, uuid)?;
        if Self::keyctl_key(e).is_some() {
            return None;
        }
        let found = self.found_key(name, e.get_str("key_file")?)?;
        pin.is_none_or(|p| p == found.0).then_some(found)
    }

    /// The source's slot of the key file K of the container NAME, as the dump
    /// found it (`tabbed_key`), and, where that is LUKS1's first active one,
    /// the iterations of the passphrase's slot (`other_iterations`).  None
    /// without the record, or with one that doesn't fit: the plan is an older
    /// dump's then.
    fn found_key(&self, name: &str, k: &str) -> Option<(u64, Option<u64>)> {
        if !restorable_key_file(k) {
            return None;
        }
        let (slot, _) = self.tabbed_key(name, k, None, false)?;
        let e = self.luks_content(name)?.get("crypttab_key_file")?;
        Some((slot?, iterations_in(e, "other_iterations")))
    }

    /// Whether the dump recorded a key file opening the container NAME.
    pub(crate) fn has_recorded_key_files(&self, name: &str) -> bool {
        self.luks_content(name)
            .is_some_and(|c| !c.arr_at(&["key_files"]).is_empty())
    }
}

/// The LUKS2 content C without the keyslots whose numbers are in OUT; None
/// when no keyslot is left that no token holds, and for LUKS1's, which has no
/// `keyslots`.
fn without_keyslots(c: &Value, out: &[u64]) -> Option<Value> {
    let held = token_slots(c);
    let mut view = c.clone();
    let slots = view.get_mut("keyslots")?.as_array_mut()?;
    slots.retain(|k| id_of(k).is_none_or(|id| !out.contains(&id)));
    let mut left = slots.iter().filter_map(id_of);
    left.any(|id| !held.contains(&id)).then_some(view)
}

impl Builder<'_> {
    /// The source's LUKS content C as the new passphrase's PBKDF cost is read
    /// from it (`luks_passphrase_keyslot`): without the keyslots of key
    /// files, so that none lends its cost to the passphrase, while another
    /// that no token holds is left; else C itself.  Those keyslots are:
    /// - the ones the dump found a key file opening (`content.key_files`);
    /// - TAB, which crypttab's `key-slot=` names for its key file (given only
    ///   where GRUB reads /boot through the container: elsewhere the first
    ///   keyslot's cost stays, audit A29);
    /// - DMCRYPT, of the key file `OpenRC`'s dmcrypt opens it with
    ///   (`dmcrypt_key`).
    ///
    /// Where they are all there are and DMCRYPT is given, `key_files`' stay
    /// in: the file in one of them holds the passphrase then (`gentoo-luks`,
    /// where crypttab's key file for the root is the passphrase of both
    /// containers).
    pub(crate) fn passphrase_cost_view(
        &self,
        name: &str,
        c: &Value,
        tab: Option<u64>,
        dmcrypt: Option<u64>,
    ) -> Value {
        // autorewritten
        let own: Vec<u64> = tab.into_iter().chain(dmcrypt).collect();
        let (recorded, _) = self.recorded_key_files(name, "", None);
        let mut all: Vec<u64> = recorded.iter().filter_map(|r| r.slot).collect();
        all.extend(&own);
        without_keyslots(c, &all)
            .or_else(|| dmcrypt.and_then(|_| without_keyslots(c, &own)))
            .unwrap_or_else(|| c.clone())
    }

    /// The LUKS2 content VIEW without N, the keyslot of crypttab's key file,
    /// where the passphrase's cost would be read from it: the passphrase's
    /// comes after it.  Left out too:
    /// - a keyslot whose key has another size, which isn't of the volume key
    ///   (cryptsetup's --unbound, or a reencryption's);
    /// - one of PBKDF2 with too few iterations for a passphrase, a random
    ///   key's (`too_cheap`).  With GRUB reading /boot through the container
    ///   these stay where there are no others: whoever asks then has the cost
    ///   measured.
    ///
    /// None when the choice doesn't fall on N, or no keyslot is left that no
    /// token holds.
    pub(crate) fn past_key_file(view: &Value, n: u64, grub: bool) -> Option<Value> {
        // autorewritten
        // DECISION(passphrase-keeps-its-own-cost): where crypttab's key file is in an earlier
        // keyslot than the passphrase, the new passphrase's keyslot costs what the next one did
        // that is dear enough for a passphrase. Alternative: what the first did, the key file's.
        // User, 2026-12-28.
        let file = luks_passphrase_keyslot(view);
        if id_of(&file) != Some(n) {
            return None;
        }
        let pbkdf2_iterations = |k: &Value| {
            let count = k.get_u64_lenient("kdf_iterations");
            count.filter(|_| k.get_str("kdf") == Some("pbkdf2"))
        };
        // With GRUB, too few is too few even where the key file's slot has
        // fewer still.
        let files_own = pbkdf2_iterations(&file).filter(|_| !grub);
        let cheap = |k: &Value| pbkdf2_iterations(k).is_some_and(|i| too_cheap(i, files_own));
        let key_bits = |k: &Value| k.get_u64_lenient("key_bits");
        let other_size = |k: &Value| key_bits(k) != key_bits(&file);

        let without = |cheap_too: bool| {
            let slots = view.arr_at(&["keyslots"]).iter();
            let out = slots.filter(|k| other_size(k) || (cheap_too && cheap(k)));
            let ids: Vec<u64> = out.filter_map(id_of).chain([n]).collect();
            without_keyslots(view, &ids)
        };
        without(true).or_else(|| if grub { without(false) } else { None })
    }
}

/// The initramfs's key file, where HOOK adds its keyslot.
fn hook_file(hook: Option<&HookKey>) -> Option<&str> {
    match hook {
        Some(HookKey::Add(file)) => Some(file),
        Some(HookKey::Note(_) | HookKey::Refused(..)) | None => None,
    }
}

/// dracut's key file, where HOOK refuses it, and the note that says why.
fn refused_file(hook: Option<&HookKey>) -> Option<(&str, &str)> {
    match hook {
        Some(HookKey::Refused(file, why)) => Some((file, why)),
        Some(HookKey::Note(_) | HookKey::Add(_)) | None => None,
    }
}

impl Builder<'_> {
    /// The key file that gets a key slot of the LUKS container NAME (opened
    /// as `open_as`), which crypttab gives no key (the caller has checked), or
    /// a `Note` saying why none does; None when nothing applies.  The format
    /// and the boot stage ask the same, so they agree.
    ///
    /// Without a record (`content.key_files`: an older dump, no file that
    /// opened it, or only entries left out) that is the initramfs's file, if
    /// `encrypt_hook_key` adds it: in the lowest free slot, at
    /// `key_file_keyslot_cost`'s cost (LUKS1: cryptsetup's benchmark).
    ///
    /// With a record it is only ever a file the record names, with its
    /// recorded slot and cost: the one `encrypt_hook_key` adds if it is
    /// there, else the first.  The file in dracut's `install_items` goes
    /// before the first even where `encrypt_hook_key` doesn't add it
    /// (mkinitcpio's then doesn't): the dump tries it for the record too
    /// (`crate::lukskeys::record`), so an `rd.luks.key=` file is there with
    /// its slot and gets it back, and a `/crypto_keyfile.bin` that opens the
    /// container as well gets a note (`recorded_key_notes`).
    ///
    /// But dracut's file is never taken where the dump's test of it
    /// (`dracut_key.opens`) said no, or gave no answer (null: the dump's
    /// warnings say why): `HookKey::Refused`.  The record and `opens` come
    /// from one test (`crate::lukskeys::test_key`), and no record stands in
    /// for its answer.
    ///
    /// The source must have had another slot beside the key file's, the
    /// passphrase's: two keyslots or more that no token holds.
    /// `encrypt_hook_key` has seen to that for the file it adds (dracut's by
    /// `dracut_key.opens`, never by a count).
    pub(crate) fn untabbed_key(&self, name: &str, open_as: &str) -> Option<Untabbed> {
        // autorewritten
        let hook = self.encrypt_hook_key(name, open_as);
        let hooks_own = hook_file(hook.as_ref());
        let (recorded, _) = self.recorded_key_files(name, open_as, hooks_own);
        let add = |path: &str, hook: bool, r: Option<&Recorded>| {
            Some(Untabbed::Add(UntabbedKey {
                path: path.to_string(),
                hook,
                recorded: r.is_some(),
                slot: r.and_then(|r| r.slot),
                cost: r.map_or_else(Vec::new, |r| self.recorded_cost(name, r)),
            }))
        };
        if let Some(file) = hooks_own {
            let r = recorded.iter().find(|r| r.path == file);
            if r.is_some() || recorded.is_empty() {
                return add(file, true, r);
            }
        }

        // A file that the record alone names, never the refused one.
        let refused = refused_file(hook.as_ref()).map(|(file, _)| file);
        let others = || recorded.iter().filter(|r| refused != Some(r.path.as_str()));
        let dracuts = match self.layout.encrypt_hook_key() {
            Some((file, .., true)) => others().find(|r| r.path == file),
            _ => None,
        };
        let Some(r) = dracuts.or_else(|| others().next()) else {
            return match hook {
                Some(HookKey::Note(why) | HookKey::Refused(_, why)) => Some(Untabbed::Note(why)),
                Some(HookKey::Add(_)) | None => None,
            };
        };
        let (had, s) = match self.source_open_keyslots(name) {
            Some(2..) => return add(&r.path, false, Some(r)),
            Some(1) => ("1".to_string(), ""),
            Some(n) => (n.to_string(), "s"),
            None => ("no record of the".to_string(), "s"),
        };
        Some(Untabbed::Note(format!(
            "{open_as}: the dump found {} opening it, but the source's LUKS header had {had} keyslot{s} no token holds, so no passphrase's slot was beside the key file's: no keyslot of it is added, and the container gets the new passphrase alone, one keyslot as the source had",
            r.path
        )))
    }

    /// What the plan says of where U comes from: `UntabbedKey::origin`, but
    /// dracut's `install_items` for the initramfs's file on a dracut system.
    pub(crate) fn untabbed_origin(&self, u: &UntabbedKey) -> String {
        if u.hook && self.hook_by_dracut() {
            "dracut's install_items, which carries it into the initramfs".to_string()
        } else {
            u.origin()
        }
    }

    /// The plan's notes on the record of the container NAME
    /// (`content.key_files`), once `untabbed_key` has chosen the file ADDED,
    /// in this order:
    /// - the entries left out (`recorded_key_files`);
    /// - why dracut's file is refused, where the record has another
    ///   (`untabbed_key` says it where not);
    /// - each file beside ADDED, to add by hand, but never the refused one;
    /// - the initramfs's file, if the record has others and not that one.
    pub(crate) fn recorded_key_notes(
        &self,
        name: &str,
        open_as: &str,
        added: Option<&str>,
    ) -> Vec<String> {
        // autorewritten
        let hook = self.encrypt_hook_key(name, open_as);
        let hooks_own = hook_file(hook.as_ref());
        let refused = refused_file(hook.as_ref());
        let (recorded, mut notes) = self.recorded_key_files(name, open_as, hooks_own);
        let paths = recorded.iter().map(|r| r.path.as_str());
        let others = paths.filter(|&k| refused.is_none_or(|(file, _)| file != k));
        if let Some((_, why)) = refused
            && others.clone().next().is_some()
        {
            notes.push(why.to_string());
        }
        if let Some(added) = added {
            notes.extend(others.filter(|&k| k != added).map(|k| {
                format!("{open_as}: the dump found {k} opening it too, and load gives one key file per container its slot back: add it by hand if it's wanted (cryptsetup luksAddKey DEVICE {k})")
            }));
        }
        if let Some(file) = hooks_own
            && !recorded.is_empty()
            && !recorded.iter().any(|r| r.path == file)
        {
            let named = if self.hook_by_dracut() {
                format!("dracut's install_items carries {file}")
            } else {
                format!("mkinitcpio's encrypt hook names {file} (FILES=)")
            };
            notes.push(format!("{open_as}: {named}, but it isn't among the key files the dump found opening it: no keyslot of it is added"));
        }
        notes
    }
}

/// The LUKS2 content C's keyslots that hold a token's own key
/// (systemd-tpm2's, clevis's).  Not those of a token that only marks a
/// passphrase's: deepin's, and cryptsetup's luks2-keyring (the passphrase it
/// finds in the kernel's keyring opens the keyslot typed, too).  None when a
/// token comes without its keyslots.
fn token_key_slots(c: &Value) -> Option<Vec<u64>> {
    // autorewritten
    let mut own = Vec::new();
    for token in c.arr_at(&["tokens"]) {
        let slots = token.get_arr("keyslots")?;
        if !matches!(
            token.get_str("type"),
            Some(crate::deepin::TOKEN | "luks2-keyring")
        ) {
            // LUKS2's JSON has a slot's number as text.
            let number = |n: &Value| n.as_u64().or_else(|| n.as_str()?.parse().ok());
            own.extend(slots.iter().filter_map(number));
        }
    }
    Some(own)
}

/// How many of the keyslots in the source's LUKS header C a passphrase or
/// key file opens: LUKS1's active ones, LUKS2's without a token's own key
/// (`token_key_slots`) and that aren't a reencryption's.  None when the dump
/// doesn't say, or has a token without its keyslots.
///
/// Counted too, as the dump doesn't tell them apart: a LUKS1 keyslot clevis
/// bound (luksmeta says so, in the header's gap, which the dump doesn't
/// record), a LUKS2 one made with --unbound (it opens no data), and, where a
/// reencryption was interrupted, the second keyslot of a passphrase, for the
/// new volume key.
fn typed_or_file_keyslots(c: &Value) -> Option<u64> {
    // autorewritten
    if version_of(c) == "1" {
        return c.get_u64_lenient("keyslots_active");
    }
    let tokens_own = token_key_slots(c)?;
    let slots = c.get_arr("keyslots")?.iter();
    let ids = slots
        .filter(|k| k.get_str("type") != Some("reencrypt"))
        .filter_map(id_of);
    Some(ids.filter(|id| !tokens_own.contains(id)).count() as u64)
}

impl Builder<'_> {
    /// A note for each LUKS container made anew whose source header had
    /// more keyslots a passphrase or key file opens than come back
    /// (`lost_keyslots`).  After the boot stage, which says which key files
    /// it adds (`key_files_added`).  A note only: nothing load does goes by
    /// it.
    pub(crate) fn lost_keyslot_notes(&mut self) {
        for made in std::mem::take(&mut self.luks_anew) {
            if let Some(note) = self.lost_keyslots(&made) {
                self.coded_note(note);
            }
        }
    }

    /// The note on M's lost keyslots.  At most two come back, the one
    /// passphrase's and the key file's the boot stage adds: that file may be
    /// refused then, or be the passphrase itself.
    ///
    /// None where the dump doesn't say how many there were, or other notes
    /// account for the rest (`keyslots_said`).  Nor where none comes back: a
    /// container that only crypttab's key file opens, with no --key-file and
    /// a boot stage that adds no key file, is refused (ostree.rs).
    fn lost_keyslots(&self, m: &MadeAnew) -> Option<Note> {
        // autorewritten
        let c = self.luks_content(&m.name)?;
        let had = typed_or_file_keyslots(c)?;
        let file = self
            .key_files_added
            .get(&m.name)
            .map(|k| format!("the key file {k}"));
        let (back, come) = match (m.passphrase, &file) {
            (None, None) => return None,
            (Some(_), None) => (1, "only 1 comes back"),
            (None, Some(_)) => (1, "at most 1 comes back"),
            (Some(_), Some(_)) => (2, "at most 2 come back"),
        };
        if had <= back + self.keyslots_said(m, c) {
            return None;
        }
        // DECISION(luks-keyslots-note): keyslots that don't come back are only counted in a
        // note. Alternative: refuse, or ask for each passphrase. User, 2026-12-27.
        let whose: Vec<&str> = m.passphrase.into_iter().chain(file.as_deref()).collect();
        let dev = match c.get_str("uuid").filter(|u| crate::stick::is_uuid(u)) {
            Some(uuid) => format!("/dev/disk/by-uuid/{uuid}"),
            None => "DEVICE".to_string(),
        };
        let luks1 = version_of(c) == "1";
        // GRUB before 2.14 opens no argon2 keyslot, luksAddKey's default:
        // PBKDF2, wherever load gives its own passphrase's that (LUKS1 has no
        // other).
        let pbkdf = if m.grub && !luks1 {
            "--pbkdf=pbkdf2 "
        } else {
            ""
        };
        // Not where load would refuse the kept header.
        let keep = if luks1 || !kept_header_requirements(c).0.is_empty() {
            String::new()
        } else {
            format!(
                ". A backup whose dump used --keep-luks-header {} brings them all back",
                m.called
            )
        };
        let text = format!(
            "{}: the source's LUKS header had {had} keyslots a passphrase or key file opens, and {come} ({}): any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey {pbkdf}{dev}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell{keep}",
            m.open_as,
            whose.join(" and "),
        );
        Some(
            Note::new(NoteCode::LuksKeyslotsLost, text)
                .with("dev", m.called.as_str())
                .with("keyslots", had)
                .with("back", back),
        )
    }

    /// How many of M's source keyslots (its content is C) a note says already
    /// don't come back, each by its key file: crypttab's behind a link, or
    /// deepin's (`deepin_key_files`); else the recorded ones beside the one
    /// that gets its slot back (`recorded_key_notes`), by their slots, but
    /// for a slot that isn't counted at all (`token_key_slots`).
    fn keyslots_said(&self, m: &MadeAnew, c: &Value) -> u64 {
        // autorewritten
        if m.tabbed {
            return u64::from(m.link_said || self.deepin_key_file(&m.open_as, c));
        }
        let max = slots_of(version_of(c));
        let tokens_own = token_key_slots(c).unwrap_or_default();
        let recorded = c
            .arr_at(&["key_files"])
            .iter()
            .filter_map(|e| e.get_u64("slot"));
        let said = recorded.filter(|n| *n < max && !tokens_own.contains(n) && m.slot != Some(*n));
        said.collect::<BTreeSet<u64>>().len() as u64
    }

    /// Whether this is deepin, and crypttab opens `open_as` (its content is C)
    /// with a key file that would be restored.
    fn deepin_key_file(&self, open_as: &str, c: &Value) -> bool {
        super::deepin::of(&self.layout.v).is_some()
            && self
                .layout
                .crypttab_entry(open_as, c.get_str("uuid"))
                .and_then(|e| e.get_str("key_file"))
                .is_some_and(restorable_key_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Value;
    use crate::load::Options;
    use crate::load::codes::{Note, NoteCode};
    use crate::load::commands::{Builder, HookKey, Names};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use std::collections::{BTreeMap, BTreeSet};

    const UUID: &str = "3f1c8a52-7b0e-4d8e-9a53-0c6d2b7e41f9";

    /// The initramfs's key file for the container, in `boot.initramfs`.
    const HOOK: &str = "/hook";

    /// Where a dump has what is on vda2.
    const ON_VDA2: [&str; 6] = ["storage", "disks", "0", "partitions", "0", "content"];

    /// LUKS1 with two keyslots, the passphrase's and a key file's.
    const TWO: &str = "'version': '1', 'keyslots_active': 2";

    /// JSON written with ' for ", and # for the container's UUID.
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"").replace('#', UUID)).unwrap()
    }

    /// A dump whose / is on dm-0, opened as "root" from the LUKS container on
    /// vda2 with CONTENT's fields; each of MORE is a path and its value.
    fn dump(content: &str, more: &[(&str, &str)]) -> Value {
        // autorewritten
        let mut v = json(
            "{'os': {'id': 'arch'}, 'boot': {}, 'storage': {
                'disks': [{'name': 'vda', 'partitions': [{'name': 'vda2'}]}],
                'dm_devices': [{'name': 'dm-0', 'slaves': ['vda2'],
                    'dm': {'dm_name': 'root', 'target': 'crypt', 'luks_uuid': '#'}}],
                'mounts': [{'target': '/', 'device': 'dm-0'}]}}",
        );
        let content = format!("{{'uuid': '#', {content}}}");
        v.at_mut(&ON_VDA2[..5])
            .unwrap()
            .put("content", json(&content));
        for (path, value) in more {
            let (parent, field) = path.split_once('/').unwrap();
            v.at_mut(&[parent]).unwrap().put(field, json(value));
        }
        v
    }

    /// What LOOK sees in a Builder of the dump V that has planned nothing.
    fn on<T>(v: &Value, look: impl FnOnce(&mut Builder<'_>) -> T) -> T {
        // autorewritten
        let layout = Layout {
            v: v.clone(),
            disks: vec![],
        };
        let opts = Options::new("l.json");
        let mapping = Mapping::default();
        look(&mut Builder {
            layout: &layout,
            dumped: &layout,
            opts: &opts,
            names: Names {
                layout: &layout,
                mapping: &mapping,
                made: BTreeMap::new(),
                nowhere: std::cell::RefCell::default(),
            },
            problems: vec![],
            notes: vec![],
            codes: vec![],
            note_codes: vec![],
            closers: vec![],
            openers: vec![],
            undo: vec![],
            opened: vec![],
            kept: vec![],
            pools: vec![],
            filesystems: vec![],
            datasets: vec![],
            mount_points: vec![],
            mounted_later: vec![],
            fam: None,
            btrfs: BTreeMap::new(),
            short: BTreeSet::new(),
            not_made: BTreeMap::new(),
            readonly_later: vec![],
            rules_later: vec![],
            zfs_mounted: std::cell::OnceCell::new(),
            be_mounts: vec![],
            be_restored: vec![],
            key_asks: vec![],
            luks_anew: vec![],
            key_files_added: BTreeMap::new(),
            under: BTreeMap::new(),
            accepted: BTreeSet::new(),
            luks_unread: vec![],
            unmade: BTreeSet::new(),
            lost_said: BTreeSet::new(),
            own_first: None,
            unlisted_btrfs_ways: vec![],
            unlisted_globs: vec![],
            grub_efi_written: None,
            zfs_set_aside: vec![],
            zfs_stale: vec![],
            md_left_out: vec![],
            unbacked: vec![],
            closed: vec![],
            left_blank: vec![],
            unseen: vec![],
            bare_groups: vec![],
            refused_groups: BTreeSet::new(),
            unmounted: vec![],
            left_empty_paths: vec![],
            restore_options: vec![],
            hidden: crate::covered::Hidden::default(),
            moved: vec![],
            moved_globs: vec![],
            moved_dirs: vec![],
            last: crate::load::landing::Last::default(),
        })
    }

    // A key file's options, and its slot among the others.

    #[test]
    fn the_other_keys_keep_out_of_the_key_files_slot() {
        // autorewritten
        for (n, max, given, want) in [
            // --key-file's key in 0, luksFormat's own choice and not said, but
            // where the key file's is 0.
            (Some(1), 8, true, (None, None)),
            (Some(0), 8, true, (Some(1), None)),
            (Some(31), 32, true, (None, None)),
            (None, 32, true, (None, None)),
            // The temporary key in the last slot but the key file's, the
            // passphrase in the first.
            (Some(1), 8, false, (Some(7), Some(0))),
            (Some(1), 32, false, (Some(31), Some(0))),
            (Some(0), 8, false, (Some(7), Some(1))),
            (Some(7), 8, false, (Some(6), Some(0))),
            (None, 8, false, (Some(7), Some(0))),
            // No room for all of them.
            (Some(0), 2, false, (Some(1), None)),
            (Some(0), 1, false, (None, None)),
            (Some(0), 1, true, (None, None)),
            (None, 1, false, (Some(0), None)),
            (None, 0, false, (None, None)),
        ] {
            assert_eq!(slots_around(n, max, given), want, "{n:?} {max} {given}");
        }
    }

    #[test]
    fn a_key_files_options_and_origin() {
        // autorewritten
        let key = |hook, slot, cost: &[&str]| UntabbedKey {
            path: "/k".into(),
            hook,
            recorded: true,
            slot,
            cost: cost.iter().map(ToString::to_string).collect(),
        };
        for (slot, cost, want) in [
            (None, &[][..], ""),
            (Some(0), &[], " --key-slot=0"),
            (None, &["--hash=x"], " --hash=x"),
            (
                Some(1),
                &["--a=1", "--b=2 3"],
                " --key-slot=1 --a=1 '--b=2 3'",
            ),
        ] {
            let options = key(false, slot, cost).add_options();
            assert_eq!(options, want, "{slot:?} {cost:?}");
        }

        let hook = "mkinitcpio's FILES=, which its encrypt hook opens it with";
        let slot = "which opened the source's key slot 3 though crypttab doesn't name it, as the dump found";
        let first = "which opened the source's key slot 0 though crypttab doesn't name it, as the dump found";
        let unknown = "which opened the source's container though crypttab doesn't name it, as the dump found";
        let dracut = "dracut's install_items, which carries it into the initramfs";
        for (key, own, on_dracut) in [
            (key(true, Some(3), &[]), hook, dracut),
            (key(false, Some(3), &[]), slot, slot),
            (key(false, Some(0), &[]), first, first),
            (key(false, None, &[]), unknown, unknown),
        ] {
            assert_eq!(key.origin(), own, "{key:?}");
            for (generator, want) in [("mkinitcpio", own), ("dracut", on_dracut)] {
                let initramfs = format!("{{'generator': '{generator}'}}");
                let v = dump("'version': '1'", &[("boot/initramfs", &initramfs)]);
                let origin = on(&v, |b| b.untabbed_origin(&key));
                assert_eq!(origin, want, "{generator} {key:?}");
            }
        }
    }

    // The dump's record of key files.

    /// `recorded_key_files` of the dump V, each file as "PATH SLOT
    /// ITERATIONS" (? where not known), and the notes without "root: ".
    fn recorded(v: &Value, prefer: Option<&str>) -> (Vec<String>, Vec<String>) {
        let (files, notes) = on(v, |b| b.recorded_key_files("dm-0", "root", prefer));
        let shown = |n: Option<u64>| n.map_or("?".to_string(), |n| n.to_string());
        let files = files.iter();
        let files = files.map(|f| format!("{} {} {}", f.path, shown(f.slot), shown(f.iterations)));
        let notes = notes.iter();
        let notes = notes.map(|n| n.strip_prefix("root: ").expect(n).to_string());
        (files.collect(), notes.collect())
    }

    #[test]
    fn each_recorded_key_file_is_checked() {
        // autorewritten
        // The entry E of a LUKS VERSION header whose slot 5 a token holds
        // (one that marks a passphrase's does too), and an entry after it,
        // which is read whatever becomes of E.
        let check = |version: &str, e: &str, want: Result<&str, String>| {
            let content = format!(
                "'version': {version}, 'tokens': [{{'type': 'luks2-keyring', 'keyslots': ['5']}}],
                'key_files': [{e}, {{'key_file': '/last', 'slot': 0}}]"
            );
            let (files, notes) = recorded(&dump(&content, &[]), None);
            let last = "/last 0 ?".to_string();
            let want = match want {
                Ok(file) => (vec![format!("/k {file}"), last], vec![]),
                Err(note) => (vec![last], vec![note]),
            };
            assert_eq!((files, notes), want, "{version} {e}");
        };
        // Its slot, and the iterations cryptsetup takes (others aren't known).
        for (version, fields, want) in [
            ("'1'", "", "? ?"),
            ("'1'", ", 'slot': null", "? ?"),
            ("'1'", ", 'slot': 7", "7 ?"),
            ("'2'", ", 'slot': 31", "31 ?"),
            // Only "1" as text is LUKS1.
            ("null", ", 'slot': 31", "31 ?"),
            ("1", ", 'slot': 31", "31 ?"),
            ("'1'", ", 'slot': 1, 'iterations': 1000", "1 1000"),
            ("'1'", ", 'iterations': 4294967295", "? 4294967295"),
            ("'1'", ", 'slot': 1, 'iterations': 999", "1 ?"),
            ("'1'", ", 'iterations': 4294967296", "? ?"),
            ("'1'", ", 'iterations': '2000'", "? ?"),
        ] {
            check(version, &format!("{{'key_file': '/k'{fields}}}"), Ok(want));
        }
        for (version, slot, why) in [
            ("'1'", "8", "which LUKS1 hasn't"),
            ("'2'", "32", "which LUKS2 hasn't"),
            ("null", "32", "which LUKS2 hasn't"),
            ("'3'", "32", "which LUKS3 hasn't"),
            ("'2'", "-1", "which LUKS2 hasn't"),
            ("'2'", "'1'", "which LUKS2 hasn't"),
            ("'2'", "5", "which a token holds"),
        ] {
            let shown = slot.replace('\'', "\"");
            let note = format!(
                "the dump found /k opening its key slot {shown}, {why} (a damaged dump): no keyslot of it is added"
            );
            check(
                version,
                &format!("{{'key_file': '/k', 'slot': {slot}}}"),
                Err(note),
            );
        }
        for k in ["/dev/sdb", "/k:LABEL=x", "k", "/etc//k", ""] {
            let note = format!(
                "the dump found \"{k}\" opening it, which isn't a file the restore brings back (an absolute path in the restored tree, written plainly): no keyslot of it is added"
            );
            check("'1'", &format!("{{'key_file': '{k}'}}"), Err(note));
        }
        for e in ["{'slot': 1}", "{'key_file': 7}", "null"] {
            let note = "an entry of the dump's key_files for it names no key file (a damaged dump): left out";
            check("'1'", e, Err(note.to_string()));
        }
    }

    #[test]
    fn one_recorded_key_file_for_each_slot() {
        // autorewritten
        // Each file as "PATH SLOT"; which are left, and "OUT STAYS" for each
        // left out for having the key of another.
        for (list, prefer, left, same) in [
            ("/a 1, /c 2", None, "/a 1, /c 2", &[][..]),
            ("/a 1, /c 2", Some("/c"), "/a 1, /c 2", &[]),
            ("/a 1, /b 1, /c 2", None, "/a 1, /c 2", &["/b /a"]),
            ("/a 1, /b 1, /c 2", Some("/a"), "/a 1, /c 2", &["/b /a"]),
            ("/a 1, /b 1, /c 2", Some("/c"), "/a 1, /c 2", &["/b /a"]),
            ("/a 1, /d 1, /b 1", None, "/a 1", &["/d /a", "/b /a"]),
            // The preferred one takes the other's place.
            ("/a 1, /c 2, /b 1", Some("/b"), "/b 1, /c 2", &["/a /b"]),
            ("/c 2, /a 1, /b 1", Some("/b"), "/c 2, /b 1", &["/a /b"]),
            // Slots that aren't known may be two.
            ("/a null, /b null", None, "/a ?, /b ?", &[]),
            // A file's first entry counts, and nothing is said.
            ("/a 1, /a 3, /c 2", None, "/a 1, /c 2", &[]),
        ] {
            let entry = |e: &str| {
                let (k, slot) = e.split_once(' ').unwrap();
                format!("{{'key_file': '{k}', 'slot': {slot}}}")
            };
            let entries: Vec<String> = list.split(", ").map(entry).collect();
            let content = format!("'version': '2', 'key_files': [{}]", entries.join(", "));
            let (files, notes) = recorded(&dump(&content, &[]), prefer);
            assert_eq!(
                files.join(", "),
                format!("{left} ?").replace(", ", " ?, "),
                "{list} {prefer:?}"
            );
            let same = same.iter().map(|same| {
                let (out, stays) = same.split_once(' ').unwrap();
                format!("the dump found {out} opening key slot 1, the same key as {stays}: it gets no slot of its own")
            });
            assert_eq!(notes, same.collect::<Vec<_>>(), "{list} {prefer:?}");
        }
    }

    #[test]
    fn a_record_that_is_no_list() {
        // autorewritten
        let damaged = "the dump's key_files for it isn't a list (a damaged dump): no key file's slot is added";
        let unnamed =
            "an entry of the dump's key_files for it names no key file (a damaged dump): left out";
        for (field, any, notes) in [
            ("'x': 0", false, &[][..]),
            ("'key_files': []", false, &[]),
            ("'key_files': null", false, &[damaged]),
            ("'key_files': {'key_file': '/k'}", false, &[damaged]),
            ("'key_files': [{'key_file': '/k', 'slot': 0}]", true, &[]),
            // Whether any is recorded doesn't ask what's wrong with it.
            ("'key_files': [{'slot': 0}]", true, &[unnamed]),
        ] {
            let v = dump(field, &[]);
            assert_eq!(recorded(&v, None).1, notes, "{field}");
            assert_eq!(on(&v, |b| b.has_recorded_key_files("dm-0")), any, "{field}");
        }
    }

    #[test]
    fn a_container_that_the_dump_knows_nothing_of() {
        // autorewritten
        let known = dump("'key_files': [{'key_file': '/k', 'slot': 0}]", &[]);
        let mut unread = known.clone();
        *unread.at_mut(&ON_VDA2).unwrap() = Value::Null;
        for (what, v, name) in [
            ("not in the dump", &known, "dm-1"),
            ("its content is null", &unread, "dm-0"),
        ] {
            on(v, |b| {
                let (files, notes) = b.recorded_key_files(name, "root", None);
                assert!(files.is_empty() && notes.is_empty(), "{what}: {notes:?}");
                assert!(!b.has_recorded_key_files(name), "{what}");
            });
        }
    }

    #[test]
    fn a_recorded_slots_cost() {
        // autorewritten
        let cost = |content: &str, slot, iterations| {
            let r = Recorded {
                path: "/k".into(),
                slot,
                iterations,
            };
            on(&dump(content, &[]), |b| b.recorded_cost("dm-0", &r)).join(" ")
        };
        let luks1 = "'version': '1', 'keyslots': [{'id': '1', 'kdf': 'argon2i'}]";
        let forced = "--pbkdf-force-iterations=5000";
        assert_eq!(cost(luks1, Some(1), Some(5000)), forced, "LUKS1");
        assert_eq!(cost(luks1, Some(1), None), "", "LUKS1, not recorded");
        assert_eq!(cost(luks1, None, Some(5000)), "", "LUKS1, slot not known");

        // LUKS2's from its keyslot alone, numbers as text or not; an entry
        // that is no keyslot is passed over.
        for (keyslot, want) in [
            (
                "'kdf': 'pbkdf2', 'kdf_hash': 'sha3-256', 'kdf_iterations': '2000', 'kdf_memory': 1, 'kdf_time': 3",
                "--pbkdf=pbkdf2 --hash=sha3-256 --pbkdf-force-iterations=2000",
            ),
            (
                "'kdf': 'argon2id', 'kdf_memory': 65536, 'kdf_cpus': 4, 'kdf_time': 6, 'kdf_iterations': 9, 'kdf_hash': 'sha256'",
                "--pbkdf=argon2id --pbkdf-memory=65536 --pbkdf-parallel=4 --pbkdf-force-iterations=6",
            ),
            (
                "'kdf': 'argon2i', 'kdf_memory': 0, 'kdf_cpus': 0, 'kdf_time': 1",
                "--pbkdf=argon2i --pbkdf-force-iterations=1",
            ),
            (
                "'kdf': 'pbkdf2', 'kdf_hash': '', 'kdf_iterations': 0",
                "--pbkdf=pbkdf2",
            ),
            ("'kdf': 'pbkdf2', 'kdf_hash': 'sha256 -q'", "--pbkdf=pbkdf2"),
            ("'kdf': 'scrypt', 'kdf_time': 6", ""),
            ("'kdf': 'argon2d', 'kdf_time': 6", ""),
            ("'kdf_time': 6", ""),
        ] {
            let content = format!(
                "'version': '2', 'keyslots': [7, {{'id': '0', 'kdf': 'argon2id'}}, {{'id': '1', {keyslot}}}]"
            );
            assert_eq!(cost(&content, Some(1), Some(5000)), want, "{keyslot}");
            assert_eq!(cost(&content, None, None), "", "slot not known: {keyslot}");
            let none = cost(&content, Some(2), Some(5000));
            assert_eq!(none, "", "no such keyslot: {keyslot}");
        }
    }

    /// crypttab's key file goes back in its slot at its cost, where the
    /// record holds; the slot is said only where nothing else says it.
    #[test]
    fn crypttabs_key_file_as_the_dump_found_it() {
        // autorewritten
        const ONE: &str = "'version': '1', 'keyslots_active': 1";
        const HELD: &str =
            "'version': '1', 'tokens': [{'type': 'luks2-keyring', 'keyslots': ['1']}]";
        const LUKS2: &str = "'version': '2', 'digest_hashes': ['sha256'], 'keyslots': [
            {'id': '0', 'kdf': 'pbkdf2', 'kdf_iterations': 1000},
            {'id': '1', 'kdf': 'argon2id', 'kdf_memory': 65536, 'kdf_cpus': 4, 'kdf_time': 6},
            {'id': '2', 'kdf': 'argon2id', 'kdf_memory': 65536},
            {'id': '31', 'kdf': 'pbkdf2', 'kdf_iterations': 3000, 'kdf_hash': 'sha512'}]";
        let forced = "--pbkdf-force-iterations=2000";
        let least = "--pbkdf-force-iterations=1000";
        let most = "--pbkdf-force-iterations=4294967295";
        let argon2 = "--pbkdf=argon2id --pbkdf-memory=65536 --pbkdf-parallel=4 --pbkdf-force-iterations=6 --hash=sha256";
        let pbkdf2 = "--pbkdf=pbkdf2 --pbkdf-force-iterations=3000 --hash=sha512";
        // The record's slot and iterations, PIN and GIVEN.
        for (content, slot, iterations, pin, given, want) in [
            (TWO, "1", "2000", None, false, Some((Some(1), forced))),
            (TWO, "7", "2000", None, false, Some((Some(7), forced))),
            (TWO, "8", "2000", None, false, None),
            (TWO, "'1'", "2000", None, false, None),
            (TWO, "null", "2000", None, false, None),
            (TWO, "1", "null", None, false, None),
            (TWO, "1", "'2000'", None, false, None),
            (TWO, "1", "999", None, false, None),
            (TWO, "1", "1000", None, false, Some((Some(1), least))),
            (TWO, "1", "4294967295", None, false, Some((Some(1), most))),
            (TWO, "1", "4294967296", None, false, None),
            (HELD, "1", "2000", None, false, None),
            (HELD, "0", "2000", None, false, Some((Some(0), forced))),
            // crypttab's key-slot= says it, or another.
            (TWO, "1", "2000", Some(1), false, Some((None, forced))),
            (TWO, "1", "2000", Some(0), false, None),
            // --key-file's key has the one slot there was, or may have been.
            (TWO, "1", "2000", None, true, Some((Some(1), forced))),
            (ONE, "1", "2000", None, true, Some((None, forced))),
            (HELD, "0", "2000", None, true, Some((None, forced))),
            (ONE, "1", "2000", None, false, Some((Some(1), forced))),
            // LUKS2's cost is its keyslot's, never the record's.
            (LUKS2, "1", "2000", None, false, Some((Some(1), argon2))),
            (LUKS2, "31", "null", None, true, Some((Some(31), pbkdf2))),
            (LUKS2, "2", "2000", None, false, None),
            (LUKS2, "3", "2000", None, false, None),
            (LUKS2, "32", "2000", None, false, None),
        ] {
            let record =
                format!("{{'key_file': '/k', 'slot': {slot}, 'iterations': {iterations}}}");
            let v = dump(&format!("{content}, 'crypttab_key_file': {record}"), &[]);
            let got = on(&v, |b| b.tabbed_key("dm-0", "/k", pin, given));
            let got = got.map(|(slot, cost)| (slot, cost.join(" ")));
            let want = want.map(|(slot, cost)| (slot, cost.to_string()));
            assert_eq!(got, want, "{content} {record} {pin:?} {given}");
            let other = on(&v, |b| b.tabbed_key("dm-0", "/other", pin, given));
            assert_eq!(other, None, "another file: {content} {record}");
        }
    }

    #[test]
    fn the_slot_of_the_key_file_a_line_names() {
        // autorewritten
        let content = |k: &str, more: &str| {
            format!(
                "'version': '1', 'crypttab_key_file': {{'key_file': '{k}', 'slot': 1, 'iterations': 2000{more}}}"
            )
        };
        let line = |k: &str| format!("[{{'name': 'root', 'device': 'UUID=#', 'key_file': '{k}'}}]");
        let entries = |k: &str| format!("{{'entries': {}}}", line(k));
        // By crypttab's line and by dmcrypt's: (dmcrypt_key, crypttab_key).
        let found = |v: &Value, pin| {
            on(v, |b| {
                let by_dmcrypt = b.dmcrypt_key("dm-0", "root", None);
                // The line is found by the UUID as well.
                let by_uuid = b.dmcrypt_key("dm-0", "x", Some(UUID));
                assert_eq!(by_uuid, by_dmcrypt, "dmcrypt's by the UUID");
                let by_crypttab = b.crypttab_key("dm-0", "root", None, pin);
                let by_uuid = b.crypttab_key("dm-0", "x", Some(UUID), pin);
                assert_eq!(by_uuid, by_crypttab, "crypttab's by the UUID");
                (by_dmcrypt, by_crypttab)
            })
        };
        for (more, other) in [
            ("", None),
            (", 'other_iterations': 999", None),
            (", 'other_iterations': 1000", Some(1000)),
            (", 'other_iterations': 4294967295", Some(4_294_967_295)),
            (", 'other_iterations': 4294967296", None),
            (", 'other_iterations': '3000'", None),
        ] {
            let slot = Some((1, other));
            let v = dump(&content("/k", more), &[("storage/crypttab", &line("/k"))]);
            assert_eq!(found(&v, None), (None, slot), "crypttab's {more}");
            let v = dump(&content("/k", more), &[("storage/dmcrypt", &entries("/k"))]);
            assert_eq!(found(&v, None), (slot, slot), "dmcrypt's {more}");
        }

        let tab = |k: &str, line: &str| dump(&content(k, ""), &[("storage/crypttab", line)]);
        for (pin, want) in [(1, Some((1, None))), (0, None)] {
            let (_, by_crypttab) = found(&tab("/k", &line("/k")), Some(pin));
            assert_eq!(by_crypttab, want, "key-slot={pin}");
        }
        for (what, v) in [
            ("no line", tab("/k", "[]")),
            ("another file", tab("/k", &line("/other"))),
            ("not in the backup", tab("/dev/sdb", &line("/dev/sdb"))),
            (
                "a key in the keyring",
                tab(
                    "/k",
                    "[{'name': 'root', 'device': 'UUID=#', 'key_file': '/k', 'options': ['keyscript=decrypt_keyctl']}]",
                ),
            ),
        ] {
            assert_eq!(found(&v, None), (None, None), "{what}");
        }
        let v = dump(
            &content("/dev/sdb", ""),
            &[("storage/dmcrypt", &entries("/dev/sdb"))],
        );
        assert_eq!(found(&v, None), (None, None), "dmcrypt, not in the backup");
    }

    // The passphrase's cost.

    /// The ids of the content C's keyslots.
    fn ids(c: &Value) -> String {
        let slots = c.arr_at(&["keyslots"]).iter();
        let ids: Vec<String> = slots
            .map(|k| k.get("id").map_or("-".into(), Value::compact))
            .collect();
        ids.join(" ").replace('"', "")
    }

    #[test]
    fn key_files_slots_dont_lend_the_passphrase_their_cost() {
        // autorewritten
        // The slots: of `key_files`, of tokens, TAB, DMCRYPT; what is left.
        for (files, held, tab, dmcrypt, left) in [
            ("", "", None, None, "0 1 0x2 -"),
            ("0", "", None, None, "1 0x2 -"),
            ("0 2", "", None, None, "1 -"),
            ("", "", Some(0), None, "1 0x2 -"),
            ("", "", None, Some(2), "0 1 -"),
            ("1", "", Some(0), None, "0x2 -"),
            ("5", "", None, None, "0 1 0x2 -"),
            // None but a token's would be left, or one of no number: all are.
            ("0", "1 2", None, None, "0 1 0x2 -"),
            ("0 1 2", "", None, None, "0 1 0x2 -"),
            ("1 2", "", Some(0), None, "0 1 0x2 -"),
            ("1", "", None, Some(0), "0x2 -"),
            // With dmcrypt's: `key_files`' stay then.
            ("1 2", "", None, Some(0), "1 0x2 -"),
            ("0 1 2", "", None, Some(1), "0 0x2 -"),
            ("2", "", Some(0), Some(1), "0x2 -"),
            ("1", "2", None, Some(0), "1 0x2 -"),
            ("", "1 2", None, Some(0), "0 1 0x2 -"),
        ] {
            let files = files.split_whitespace();
            let files: Vec<String> = files
                .map(|n| format!("{{'key_file': '/k{n}', 'slot': {n}}}"))
                .collect();
            let held: Vec<String> = held.split_whitespace().map(|n| format!("'{n}'")).collect();
            let v = dump(
                &format!(
                    "'version': '2', 'keyslots': [{{'id': '0'}}, {{'id': 1}}, {{'id': '0x2'}}, {{}}],
                    'tokens': [{{'type': 'luks2-keyring', 'keyslots': [{}]}}], 'key_files': [{}]",
                    held.join(", "),
                    files.join(", ")
                ),
                &[],
            );
            on(&v, |b| {
                let c = b.luks_content("dm-0").unwrap();
                let mut view = b.passphrase_cost_view("dm-0", c, tab, dmcrypt);
                let case = format!("{files:?} {held:?} {tab:?} {dmcrypt:?}");
                assert_eq!(ids(&view), left, "{case}");
                view.put("keyslots", c.get("keyslots").unwrap().clone());
                assert_eq!(&view, c, "the rest stays: {case}");
            });
        }
        // LUKS1's record has no keyslots.
        let v = dump("'version': '1', 'keyslots_active': 2", &[]);
        on(&v, |b| {
            let c = b.luks_content("dm-0").unwrap();
            let view = b.passphrase_cost_view("dm-0", c, Some(0), Some(1));
            assert_eq!(&view, c, "LUKS1");
        });
    }

    #[test]
    fn the_passphrases_slot_after_crypttabs_key_file() {
        // autorewritten
        // The keyslots, 0 on, each "KDF ITERATIONS" and its key's bits if not
        // 512; which are left past the key file's, 0, without GRUB and with
        // it ("": no view).
        for (slots, without, with) in [
            ("pbkdf2 5000000", "", ""),
            ("pbkdf2 5000000, pbkdf2 1500000", "1", "1"),
            ("pbkdf2 5000000, argon2id 1000 '512'", "1", "1"),
            // Too cheap for a passphrase; with GRUB, better than none.
            ("pbkdf2 5000000, pbkdf2 1000, pbkdf2 1500000", "2", "2"),
            ("pbkdf2 5000000, pbkdf2 99999", "", "1"),
            ("pbkdf2 5000000, pbkdf2 '99999'", "", "1"),
            ("pbkdf2 5000000, pbkdf2 100000", "1", "1"),
            ("argon2id 9, pbkdf2 99999", "", "1"),
            ("pbkdf2 5000000, pbkdf2 null", "1", "1"),
            // Not where the key file's is cheaper still, but for GRUB.
            ("pbkdf2 1000, pbkdf2 1001, pbkdf2 100000", "1 2", "2"),
            ("pbkdf2 1000, pbkdf2 1000", "", "1"),
            // Not of the volume key.
            ("pbkdf2 5000000, pbkdf2 1500000 256, argon2i 4", "2", "2"),
            ("pbkdf2 5000000, pbkdf2 1500000 1024, argon2i 4", "2", "2"),
            ("pbkdf2 5000000, pbkdf2 1500000 256", "", ""),
            ("pbkdf2 5000000, pbkdf2 1500000 null", "", ""),
            ("pbkdf2 5000000 null, pbkdf2 1500000 null", "1", "1"),
            ("pbkdf2 5000000, pbkdf2 1000, pbkdf2 1500000 256", "", "1"),
        ] {
            let keyslot = |(id, slot): (usize, &str)| {
                let mut words = slot.split(' ');
                let (kdf, iterations) = (words.next().unwrap(), words.next().unwrap());
                let bits = words.next().unwrap_or("512");
                format!(
                    "{{'id': '{id}', 'kdf': '{kdf}', 'kdf_iterations': {iterations}, 'key_bits': {bits}}}"
                )
            };
            let keyslots: Vec<String> = slots.split(", ").enumerate().map(keyslot).collect();
            let view = json(&format!("{{'keyslots': [{}]}}", keyslots.join(", ")));
            for (grub, want) in [(false, without), (true, with)] {
                let past = |n| Builder::past_key_file(&view, n, grub).map(|v| ids(&v));
                assert_eq!(past(0).unwrap_or_default(), want, "{slots}, GRUB {grub}");
                // The passphrase's cost isn't read from 1.
                assert_eq!(past(1), None, "{slots}, GRUB {grub}, past 1");
            }
        }
        // A token's: never the passphrase's, nor what its cost is read from.
        let held = json(
            "{'keyslots': [{'id': '0'}, {'id': '1'}, {'id': '2'}],
            'tokens': [{'type': 'systemd-tpm2', 'keyslots': ['0']}]}",
        );
        let past = |n| Builder::past_key_file(&held, n, true).map(|v| ids(&v));
        assert_eq!(past(0), None, "a token's is first");
        assert_eq!(past(1).as_deref(), Some("0 2"), "after a token's");
        let held =
            json("{'keyslots': [{'id': '0'}, {'id': '1'}], 'tokens': [{'keyslots': ['1']}]}");
        let past = Builder::past_key_file(&held, 0, true);
        assert_eq!(past, None, "only a token's after it");
        let past = Builder::past_key_file(&json("{}"), 0, true);
        assert_eq!(past, None, "no keyslots");
    }

    // The key file that crypttab doesn't name.

    /// `boot.initramfs` with mkinitcpio's encrypt hook, the file there or not.
    fn mkinitcpio(present: bool) -> String {
        format!(
            "{{'generator': 'mkinitcpio', 'encrypt_key':
            {{'file': '{HOOK}', 'present': {present}, 'cryptdevice': ['UUID=#:root']}}}}"
        )
    }

    /// The same with dracut's `install_items`, and what OPENS says.
    fn dracut(opens: &str) -> String {
        format!(
            "{{'generator': 'dracut', 'dracut_key':
            {{'file': '{HOOK}', 'present': true, 'luks_uuid': ['#'], 'opens': {opens}}}}}"
        )
    }

    /// What the plan does with a root in LUKS with this HEADER and the recorded
    /// key FILES, on a system (its ID, and `boot.initramfs`):
    /// `untabbed_key`'s answer in short, and `recorded_key_notes`' notes.
    /// "why" stands for `encrypt_hook_key`'s own words.
    fn untabbed(
        (os, initramfs): &(&str, String),
        header: &str,
        files: &[&str],
    ) -> (String, Vec<String>) {
        // autorewritten
        let files = files.join(", ");
        let content = format!("{header}, 'key_files': [{files}]");
        let mut v = dump(&content, &[("boot/initramfs", initramfs)]);
        v.put("os", json(&format!("{{'id': '{os}'}}")));
        on(&v, |b| {
            let why = match b.encrypt_hook_key("dm-0", "root") {
                Some(HookKey::Note(why) | HookKey::Refused(_, why)) => why,
                _ => String::new(),
            };
            let short = |note: String| if note == why { "why".to_string() } else { note };
            let (answer, added) = match b.untabbed_key("dm-0", "root") {
                None => ("none".to_string(), None),
                Some(Untabbed::Note(note)) => (short(note), None),
                Some(Untabbed::Add(u)) => {
                    let by = if u.hook { "hook" } else { "record" };
                    let recorded = if u.recorded { "" } else { ", not recorded" };
                    (
                        format!("{by}: {}{}{recorded}", u.path, u.add_options()),
                        Some(u.path),
                    )
                }
            };
            let notes = b.recorded_key_notes("dm-0", "root", added.as_deref());
            (answer, notes.into_iter().map(short).collect())
        })
    }

    const A1: &str = "{'key_file': '/a', 'slot': 1, 'iterations': 2000}";
    const B2: &str = "{'key_file': '/b', 'slot': 2}";
    const C: &str = "{'key_file': '/c'}";
    const HOOK3: &str = "{'key_file': '/hook', 'slot': 3, 'iterations': 4000}";
    const HOOK1: &str = "{'key_file': '/hook', 'slot': 1}";

    #[test]
    fn the_key_file_that_gets_its_slot_back() {
        // autorewritten
        const A: &str = "record: /a --key-slot=1 --pbkdf-force-iterations=2000";
        const B: &str = "record: /b --key-slot=2";
        const BY_HOOK: &str = "hook: /hook --key-slot=3 --pbkdf-force-iterations=4000";
        const BY_RECORD: &str = "record: /hook --key-slot=3 --pbkdf-force-iterations=4000";
        const UNRECORDED: &str = "hook: /hook, not recorded";
        let none = ("arch", "{}".to_string());
        let hook = ("arch", mkinitcpio(true));
        let absent = ("arch", mkinitcpio(false));
        let opens = ("mocaccinoos", dracut("{'#': true}"));
        let shut = ("mocaccinoos", dracut("{'#': false}"));
        let unsure = ("mocaccinoos", dracut("{'#': null}"));
        let untried = ("mocaccinoos", dracut("{}"));
        // `encrypt_hook_key` leaves dracut's file alone there.
        let other = ("arch", dracut("{'#': false}"));
        // The notes: "why", the generator whose file isn't recorded, or the
        // file to add by hand.
        for (system, files, want, notes) in [
            (&none, &[][..], "none", &[][..]),
            (&none, &[A1], A, &[]),
            (&none, &[B2, A1, HOOK3], B, &["/a", "/hook"]),
            (&none, &[C], "record: /c", &[]),
            // The initramfs's file, recorded or with no record at all.
            (&hook, &[], UNRECORDED, &[]),
            (&hook, &[HOOK3], BY_HOOK, &[]),
            (&hook, &[A1, HOOK3], BY_HOOK, &["/a"]),
            (&opens, &[], UNRECORDED, &[]),
            (&opens, &[A1, HOOK3], BY_HOOK, &["/a"]),
            // The record hasn't it: the record's first.
            (&hook, &[A1], A, &["mkinitcpio"]),
            (&opens, &[A1, B2], A, &["/b", "dracut"]),
            // It is only noted: dracut's goes first still.
            (&absent, &[], "why", &[]),
            (&absent, &[A1, HOOK3], A, &["/hook"]),
            (&untried, &[], "why", &[]),
            (&untried, &[A1, HOOK3], BY_RECORD, &["/a"]),
            (&untried, &[A1], A, &[]),
            (&other, &[A1, HOOK3], BY_RECORD, &["/a"]),
            (&other, &[], "none", &[]),
            // The dump's test of dracut's said no, or wasn't sure.
            (&shut, &[], "why", &[]),
            (&shut, &[HOOK3], "why", &[]),
            (&shut, &[HOOK3, A1, B2], A, &["why", "/b"]),
            (&unsure, &[HOOK3], "why", &[]),
            (&unsure, &[HOOK3, A1], A, &["why"]),
        ] {
            let unfound = |named: &str| {
                format!(
                    "root: {named}, but it isn't among the key files the dump found opening it: no keyslot of it is added"
                )
            };
            let in_full = |note: &&str| match *note {
                "why" => "why".to_string(),
                "mkinitcpio" => unfound("mkinitcpio's encrypt hook names /hook (FILES=)"),
                "dracut" => unfound("dracut's install_items carries /hook"),
                k => format!(
                    "root: the dump found {k} opening it too, and load gives one key file per container its slot back: add it by hand if it's wanted (cryptsetup luksAddKey DEVICE {k})"
                ),
            };
            let notes: Vec<String> = notes.iter().map(in_full).collect();
            assert_eq!(
                untabbed(system, TWO, files),
                (want.to_string(), notes),
                "{system:?} {files:?}"
            );
        }
    }

    /// The notes on the entries left out come first; and of two files with
    /// one key, the initramfs's stays only where it gets a keyslot.
    #[test]
    fn the_plans_notes_on_a_damaged_record() {
        // autorewritten
        let same = |out: &str, stays: &str| {
            format!(
                "root: the dump found {out} opening key slot 1, the same key as {stays}: it gets no slot of its own"
            )
        };
        let unnamed = "root: an entry of the dump's key_files for it names no key file (a damaged dump): left out";
        let a = "record: /a --key-slot=1 --pbkdf-force-iterations=2000";
        let hook = ("arch", mkinitcpio(true));
        let shut = ("mocaccinoos", dracut("{'#': false}"));
        for (system, files, want, notes) in [
            (
                &hook,
                [A1, HOOK1],
                "hook: /hook --key-slot=1",
                vec![same("/a", "/hook")],
            ),
            (
                &shut,
                [A1, HOOK1],
                a,
                vec![same("/hook", "/a"), "why".into()],
            ),
            (&shut, [A1, "{}"], a, vec![unnamed.into(), "why".into()]),
        ] {
            assert_eq!(
                untabbed(system, TWO, &files),
                (want.to_string(), notes),
                "{system:?} {files:?}"
            );
        }
    }

    #[test]
    fn no_slot_for_a_recorded_key_file_without_a_passphrases_beside_it() {
        // autorewritten
        let active = |n: &str| format!("'version': '1', 'keyslots_active': {n}");
        // Its passphrase's keyslot is one that a token marks.
        let marked = "'version': '2', 'keyslots': [{'id': '0'}, {'id': '1'}],
            'tokens': [{'type': 'luks2-keyring', 'keyslots': ['0']}]";
        for (header, had) in [
            (active("0"), "0 keyslots"),
            (active("1"), "1 keyslot"),
            (active("null"), "no record of the keyslots"),
            (marked.to_string(), "1 keyslot"),
        ] {
            let want = format!(
                "root: the dump found /a opening it, but the source's LUKS header had {had} no token holds, so no passphrase's slot was beside the key file's: no keyslot of it is added, and the container gets the new passphrase alone, one keyslot as the source had"
            );
            let got = untabbed(&("arch", "{}".to_string()), &header, &[A1, B2]);
            assert_eq!(got, (want, vec![]), "{header}");
        }
        // dracut's own test stands in for the count.
        let opens = ("mocaccinoos", dracut("{'#': true}"));
        let (got, _) = untabbed(&opens, &active("1"), &[HOOK3]);
        assert!(got.starts_with("hook: "), "dracut's: {got}");
    }

    // The note on lost keyslots.

    /// The container on dm-0, opened again by one passphrase.
    fn made() -> MadeAnew {
        // autorewritten
        MadeAnew {
            name: "dm-0".into(),
            open_as: "root".into(),
            called: "vda2".into(),
            passphrase: Some("the new passphrase"),
            grub: false,
            link_said: false,
            tabbed: false,
            slot: None,
        }
    }

    /// `lost_keyslot_notes`' notes on ANEW, the boot stage adding FILE to
    /// dm-0.
    fn lost(v: &Value, anew: Vec<MadeAnew>, file: Option<&str>) -> Vec<Note> {
        // autorewritten
        on(v, |b| {
            b.luks_anew = anew;
            b.key_files_added = file
                .map(|k| ("dm-0".into(), k.into()))
                .into_iter()
                .collect();
            b.lost_keyslot_notes();
            assert!(b.luks_anew.is_empty(), "each is done once");
            let texts: Vec<&str> = b.note_codes.iter().map(|n| n.text.as_str()).collect();
            assert_eq!(b.notes, texts, "the notes and their codes");
            std::mem::take(&mut b.note_codes)
        })
    }

    /// A content with N keyslots that a passphrase or key file opens.
    fn keyslots(version: &str, n: u64) -> String {
        if version == "1" {
            return format!("'version': '1', 'keyslots_active': {n}");
        }
        let slots: Vec<String> = (0..n).map(|id| format!("{{'id': '{id}'}}")).collect();
        format!("'version': '2', 'keyslots': [{}]", slots.join(", "))
    }

    #[test]
    fn what_the_note_on_lost_keyslots_says() {
        // autorewritten
        const KEEP: &str =
            ". A backup whose dump used --keep-luks-header vda2 brings them all back";
        const OPAL: &str = ", 'config_requirements': {'mandatory': ['opal']}";
        const FUTURE: &str = ", 'config_requirements': {'mandatory': ['future']}";
        let check = |content: &str,
                     anew: MadeAnew,
                     file,
                     come: &str,
                     back: u64,
                     pbkdf: &str,
                     keep: &str| {
            let text = format!(
                "root: the source's LUKS header had 3 keyslots a passphrase or key file opens, and {come}: any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey {pbkdf}/dev/disk/by-uuid/{UUID}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell{keep}"
            );
            let want = Note::new(NoteCode::LuksKeyslotsLost, text);
            let want = want
                .with("dev", "vda2")
                .with("keyslots", 3_u64)
                .with("back", back);
            let notes = lost(&dump(content, &[]), vec![anew], file);
            assert_eq!(
                notes.iter().map(Note::to_json).collect::<Vec<_>>(),
                [want.to_json()],
                "{come}, {content}"
            );
        };
        let given = Some("--key-file's key");
        for (passphrase, file, come, back) in [
            (given, None, "only 1 comes back (--key-file's key)", 1),
            (
                None,
                Some("/k"),
                "at most 1 comes back (the key file /k)",
                1,
            ),
            (
                given,
                Some("/k"),
                "at most 2 come back (--key-file's key and the key file /k)",
                2,
            ),
        ] {
            let anew = MadeAnew {
                passphrase,
                ..made()
            };
            check(&keyslots("2", 3), anew, file, come, back, "", KEEP);
        }
        for (version, more, grub, pbkdf, keep) in [
            // GRUB opens PBKDF2, all that LUKS1 has.
            ("2", "", true, "--pbkdf=pbkdf2 ", KEEP),
            ("1", "", true, "", ""),
            // No header is kept that load refuses, nor LUKS1's.
            ("1", "", false, "", ""),
            ("2", OPAL, false, "", ""),
            ("2", FUTURE, false, "", KEEP),
        ] {
            let content = format!("{}{more}", keyslots(version, 3));
            let anew = MadeAnew { grub, ..made() };
            check(
                &content,
                anew,
                None,
                "only 1 comes back (the new passphrase)",
                1,
                pbkdf,
                keep,
            );
        }
        // A UUID that isn't one goes into no command.
        for uuid in ["'$(x)'", "null"] {
            let mut v = dump(&keyslots("1", 2), &[]);
            v.at_mut(&ON_VDA2).unwrap().put("uuid", json(uuid));
            let notes = lost(&v, vec![made()], None);
            assert!(
                notes[0].text.contains("(cryptsetup luksAddKey DEVICE)"),
                "{uuid}"
            );
        }
    }

    #[test]
    fn keyslots_that_a_passphrase_or_key_file_opens() {
        // autorewritten
        let luks2 = |tokens: &str| {
            format!(
                "'version': '2', 'keyslots': [{{'id': '0'}}, {{'id': 1}}, {{'id': '2'}}, {{'id': '3'}}], 'tokens': [{tokens}]"
            )
        };
        for (content, had) in [
            ("'version': '1', 'keyslots_active': 3".to_string(), Some(3)),
            ("'version': '1', 'keyslots_active': '3'".to_string(), Some(3)),
            ("'version': '1'".to_string(), None),
            ("'version': '2'".to_string(), None),
            // No version is LUKS2's.
            ("'keyslots_active': 3".to_string(), None),
            (luks2(""), Some(4)),
            (luks2("{'type': 'systemd-tpm2', 'keyslots': ['1']}"), Some(3)),
            (luks2("{'type': 'clevis', 'keyslots': [0, 'x', '2']}"), Some(2)),
            (luks2("{'keyslots': ['1']}"), Some(3)),
            (luks2("{'type': 'systemd-tpm2', 'keyslots': ['1']}, {'type': 'clevis', 'keyslots': ['2']}"), Some(2)),
            // These mark a passphrase's.
            (luks2("{'type': 'usec-full-crypt', 'keyslots': ['1']}"), Some(4)),
            (luks2("{'type': 'luks2-keyring', 'keyslots': ['1']}"), Some(4)),
            (luks2("{'type': 'luks2-keyring', 'keyslots': ['1']}, {'type': 'clevis', 'keyslots': ['1']}"), Some(3)),
            // Whose keyslots aren't known.
            (luks2("{'type': 'clevis'}"), None),
            (luks2("{'type': 'luks2-keyring'}"), None),
            (
                "'keyslots': [{'id': '0', 'type': 'luks2'}, {'id': '1', 'type': 'reencrypt'}, {'id': '2'}, {}]".to_string(),
                Some(2),
            ),
        ] {
            let notes = lost(&dump(&content, &[]), vec![made()], None);
            let said = notes.first().map(|n| n.field("keyslots").and_then(Value::as_u64).unwrap());
            assert_eq!(said, had, "{content}");
        }
    }

    /// How many keyslots other notes account for (SAID).  One comes back, so
    /// the note is there from SAID + 2 keyslots on, and not with fewer.
    #[test]
    fn keyslots_that_other_notes_have() {
        // autorewritten
        let tabbed = || MadeAnew {
            tabbed: true,
            ..made()
        };
        let link = || MadeAnew {
            link_said: true,
            ..tabbed()
        };
        let slot = |n| MadeAnew {
            slot: Some(n),
            ..made()
        };
        let line = |k: &str| format!("[{{'name': 'x', 'device': 'UUID=#', 'key_file': '{k}'}}]");
        let files = "'key_files': [{'key_file': '/a', 'slot': 1}, {'key_file': '/b', 'slot': 7},
            {'key_file': '/copy', 'slot': 1}, {'key_file': '/c'}, {'key_file': '/d', 'slot': '2'},
            {'key_file': '/e', 'slot': 8}, {'key_file': '/f', 'slot': 31}, {'key_file': '/g', 'slot': 32}]";
        let token =
            |kind: &str| format!("{files}, 'tokens': [{{'type': '{kind}', 'keyslots': ['8']}}]");
        let (clevis, keyring) = (token("clevis"), token("luks2-keyring"));
        let (k, stick) = (line("/k"), line("/dev/sdb"));
        let (k, stick) = (("storage/crypttab", &*k), ("storage/crypttab", &*stick));
        let named = ("storage/crypttab", "[{'name': 'root', 'key_file': '/k'}]");
        let deepin = ("boot/deepin", "{}");
        for (what, version, content, more, anew, said) in [
            ("nothing", "1", "'x': 0", &[][..], made(), 0),
            ("LUKS1's slots", "1", files, &[], made(), 2),
            ("LUKS2's slots", "2", files, &[], made(), 4),
            ("but the one back", "1", files, &[], slot(7), 1),
            ("but a token's", "2", &clevis, &[], made(), 3),
            ("a passphrase's too", "2", &keyring, &[], made(), 4),
            ("crypttab's", "1", files, &[], tabbed(), 0),
            ("behind a link", "1", files, &[], link(), 1),
            ("deepin's", "1", files, &[deepin, k], tabbed(), 1),
            ("found by name", "1", files, &[deepin, named], tabbed(), 1),
            ("deepin's, a link", "1", files, &[deepin, k], link(), 1),
            ("on a stick", "1", files, &[deepin, stick], tabbed(), 0),
            ("no line", "1", files, &[deepin], tabbed(), 0),
            ("not deepin", "1", files, &[k], tabbed(), 0),
        ] {
            let noted = |n: &u64| {
                let content = format!("{}, {content}", keyslots(version, *n));
                !lost(&dump(&content, more), vec![anew.clone()], None).is_empty()
            };
            // The least number of keyslots that gets the note.
            assert_eq!((0..9).find(noted), Some(said + 2), "{what}");
        }
    }

    #[test]
    fn a_note_for_each_container_that_lost_some() {
        // autorewritten
        let mut v = dump(&keyslots("2", 2), &[]);
        // dm-1, whose keyslots an older dump didn't count.
        for (list, entry) in [
            ("disks", "{'name': 'vdb', 'content': {'version': '1'}}"),
            ("dm_devices", "{'name': 'dm-1', 'slaves': ['vdb']}"),
        ] {
            let list = v.at_mut(&["storage", list]).unwrap();
            list.as_array_mut().unwrap().push(json(entry));
        }
        let as_name = |open_as: &str| MadeAnew {
            open_as: open_as.into(),
            ..made()
        };
        let on_dm = |name: &str| MadeAnew {
            name: name.into(),
            ..made()
        };
        let closed = MadeAnew {
            passphrase: None,
            ..made()
        };
        // dm-9 isn't in the dump.
        let (uncounted, unknown) = (on_dm("dm-1"), on_dm("dm-9"));
        let anew = vec![as_name("a"), uncounted, unknown, closed, as_name("b")];
        let notes = lost(&v, anew, None);
        let names: Vec<&str> = notes.iter().map(|n| &n.text[..2]).collect();
        assert_eq!(names, ["a:", "b:"]);
        let notes = lost(&v, vec![made()], Some("/k"));
        assert!(notes.is_empty(), "both come back");
    }
}
