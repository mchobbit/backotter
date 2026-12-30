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

    #[test]
    fn slots_around_keeps_the_source_slots() {
        // Linux Lite: the key file in slot 1.  --key-file's key in 0
        // (luksFormat's own choice, not said); the temporary key in 7
        // (LUKS1) or 31 (LUKS2), the passphrase in 0.
        assert_eq!(slots_around(Some(1), 8, true), (None, None));
        assert_eq!(slots_around(Some(1), 8, false), (Some(7), Some(0)));
        assert_eq!(slots_around(Some(1), 32, false), (Some(31), Some(0)));
        // The key file in slot 0: the passphrase goes to 1.
        assert_eq!(slots_around(Some(0), 8, true), (Some(1), None));
        assert_eq!(slots_around(Some(0), 8, false), (Some(7), Some(1)));
        // The key file in the last slot: the temporary key below it.
        assert_eq!(slots_around(Some(7), 8, false), (Some(6), Some(0)));
        // Its slot unknown: the temporary key out of the way still, the
        // passphrase in 0 (the key file then takes 1, the lowest free).
        assert_eq!(slots_around(None, 8, false), (Some(7), Some(0)));
        assert_eq!(slots_around(None, 32, true), (None, None));
    }

    #[test]
    fn add_options_quote_and_order() {
        let k = UntabbedKey {
            path: "/crypto_keyfile.bin".into(),
            hook: false,
            recorded: true,
            slot: Some(1),
            cost: vec!["--pbkdf-force-iterations=1000000".into()],
        };
        assert_eq!(k.add_options(), " --key-slot=1 --pbkdf-force-iterations=1000000");
        let none = UntabbedKey {
            slot: None,
            cost: vec![],
            ..k
        };
        assert_eq!(none.add_options(), "");
    }
}
