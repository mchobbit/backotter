//! load's side of `crate::lukskeys`: a key file the source's dump found
//! opening a LUKS container that crypttab gives no key (`content.key_files`:
//! Calamares's luksbootkeyfile, `/crypto_keyfile.bin` in key slot 1 beside
//! the passphrase's, crypttab's key field `none`; Linux Lite 8.2,
//! docs/design/linuxlite.md "The key file's key slot").  The container is
//! made as one whose key file mkinitcpio's encrypt hook names (pearOS's,
//! `Builder::encrypt_hook_key`): the temporary key and a new passphrase
//! (--key-file's, else asked for in assemble), and the boot stage adds the
//! restored file's key slot and removes the temporary key.
//!
//! Only from the dump's record: no record (an older dump, or a file that
//! opened nothing), no slot added, the hook's file as before.  With a
//! record, only a file it names (the initramfs's when it does: the hook's,
//! or dracut's), and only when the source had a keyslot beside the key
//! file's: for mkinitcpio's hook file and a file the record alone names,
//! two keyslots or more no token holds; for dracut's file, the dump's
//! `dracut_key.opens` instead (`Builder::encrypt_hook_key`), never a
//! keyslot count, as below: where `opens` says false, or null (the dump
//! tried and the answer isn't known), no record of dracut's file adds it
//! (`HookKey::Refused`).  The record's slot
//! number is kept: the key file goes back in the source's slot
//! (`--key-slot`), the passphrase in the lowest other one (the temporary
//! key in the highest, out of their way; so too when the slot is
//! unknown), and the key file's slot gets the source's PBKDF cost (LUKS1:
//! its iterations, which the dump read from the header; LUKS2: its
//! keyslot's KDF, memory, threads and time), as the passphrase's does,
//! whose LUKS2 cost never comes from a key file's slot.  A restored file
//! that isn't a plain file in the tree gets no slot: the boot step warns
//! and goes on.
//!
//! `MocaccinoOS`'s key file (dracut's `install_items`,
//! `boot.initramfs.dracut_key`, docs/design/mocaccino.md) comes through
//! `encrypt_hook_key` as the hook's does, so it is the same one key file:
//! with a record naming it, its slot goes back with the recorded number
//! and cost; without one (an older dump), as `dracut_key.opens` says, in
//! the lowest free slot at `key_file_keyslot_cost`'s cost (LUKS1:
//! cryptsetup's benchmark).  One luksAddKey either way.  The dump tries
//! dracut's file for the record too (`crate::lukskeys::record`), so an
//! `rd.luks.key=` file other than /crypto_keyfile.bin is in it with its
//! slot, and is the one that gets it back: a /crypto_keyfile.bin that
//! opens the container as well gets a note (add it by hand), not the
//! initramfs's slot.  The dump tries that file on a device once
//! (`crate::lukskeys::test_key`): the record and `opens` are one answer.

use super::codes::{Note, NoteCode};
use super::commands::{Builder, HookKey, kept_header_requirements, restorable_key_file};
use super::shell_quote;
use crate::json::Value;

/// A key file to give a key slot of its own in a container crypttab gives
/// no key: mkinitcpio's encrypt-hook file, or one the dump recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UntabbedKey {
    /// The file's path in the restored tree.
    pub path: String,
    /// mkinitcpio's encrypt hook names it (FILES=), or dracut's
    /// `install_items` carries it (`MocaccinoOS`, `boot.initramfs.dracut_key`;
    /// `Builder::untabbed_origin` words it).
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
        self.slot
            .map(|n| format!("--key-slot={n}"))
            .into_iter()
            .chain(self.cost.iter().cloned())
            .map(|o| format!(" {}", shell_quote(&o)))
            .collect()
    }

    /// What the plan says of where it comes from.
    pub(crate) fn origin(&self) -> String {
        if self.hook {
            "mkinitcpio's FILES=, which its encrypt hook opens it with".to_string()
        } else {
            match self.slot {
                Some(n) => format!("which opened the source's key slot {n} though crypttab doesn't name it, as the dump found"),
                None => "which opened the source's container though crypttab doesn't name it, as the dump found".to_string(),
            }
        }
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
    /// Its source name (dm-0), the name it's opened as, and what messages
    /// call the device it's on.
    pub name: String,
    pub open_as: String,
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
    /// Else the recorded slot, if known, of the key file that gets one
    /// (`untabbed_key`).
    pub slot: Option<u64>,
}

/// One checked entry of `content.key_files`.
struct Recorded {
    path: String,
    slot: Option<u64>,
    iterations: Option<u64>,
}

/// The key slots LUKS VERSION has (`crate::lukskeys::slots_of`).
fn slots_of(version: &str) -> u64 {
    crate::lukskeys::slots_of(version)
}

/// For a key file going back in key slot N of a LUKS container with MAX
/// slots: (luksFormat's `--key-slot`, the new passphrase's `--key-slot`).
/// Made with --key-file's key (GIVEN): that key takes the lowest slot but
/// N (said only when it isn't 0, luksFormat's own choice).  Made with the
/// temporary key: it takes the highest but N, and the passphrase the
/// lowest of the rest, so that once the temporary key is gone the slots
/// are the source's.  N unknown (the dump's cryptsetup didn't say): with
/// --key-file's key, cryptsetup's own choice; with the temporary key, it
/// in the highest slot and the passphrase in the lowest still, and the
/// key file then takes the lowest free one, as luksAddKey did there.
pub(crate) fn slots_around(n: Option<u64>, max: u64, given: bool) -> (Option<u64>, Option<u64>) {
    let lowest = |not: &[u64]| (0..max).find(|i| !not.contains(i));
    match (n, given) {
        (Some(n), true) => (lowest(&[n]).filter(|&p| p != 0), None),
        (None, true) => (None, None),
        (Some(n), false) => {
            let t = (0..max).rev().find(|&i| i != n);
            (t, t.and_then(|t| lowest(&[n, t])))
        }
        (None, false) => {
            let t = max.checked_sub(1);
            (t, t.and_then(|t| lowest(&[t])))
        }
    }
}

impl Builder<'_> {
    /// The LUKS content under the container NAME.
    fn luks_content(&self, name: &str) -> Option<&Value> {
        self.layout
            .slaves(name)
            .first()
            .and_then(|u| self.layout.content(u))
    }

    /// The container NAME's `content.key_files`, checked: those whose key
    /// file is a path the restore brings back (written plainly) and whose
    /// slot the LUKS version has and no token holds, one per slot (PREFER's,
    /// mkinitcpio's encrypt-hook file, when two files hold the same key,
    /// else the first); and a note (OPEN_AS's) for each left out.  Empty
    /// for a dump without the field.
    fn recorded_key_files(&self, name: &str, open_as: &str, prefer: Option<&str>) -> (Vec<Recorded>, Vec<String>) {
        let mut out: Vec<Recorded> = Vec::new();
        let mut notes = Vec::new();
        let Some(c) = self.luks_content(name) else {
            return (out, notes);
        };
        let Some(list) = c.get("key_files") else {
            return (out, notes);
        };
        let Some(list) = list.as_array() else {
            notes.push(format!("{open_as}: the dump's key_files for it isn't a list (a damaged dump): no key file's slot is added"));
            return (out, notes);
        };
        let version = c.get("version").and_then(Value::as_str).unwrap_or("2");
        let max = slots_of(version);
        let held = crate::lukskeys::token_slots(c);
        for e in list {
            let Some(k) = e.get("key_file").and_then(Value::as_str) else {
                notes.push(format!("{open_as}: an entry of the dump's key_files for it names no key file (a damaged dump): left out"));
                continue;
            };
            if !restorable_key_file(k) || !crate::lukskeys::normal_path(k) {
                notes.push(format!("{open_as}: the dump found {k:?} opening it, which isn't a file the restore brings back (an absolute path in the restored tree, written plainly): no keyslot of it is added"));
                continue;
            }
            let slot = match e.get("slot") {
                None | Some(Value::Null) => None,
                Some(v) => match v.as_u64().filter(|&n| n < max) {
                    Some(n) => Some(n),
                    None => {
                        notes.push(format!("{open_as}: the dump found {k} opening its key slot {}, which LUKS{version} hasn't (a damaged dump): no keyslot of it is added", v.compact()));
                        continue;
                    }
                },
            };
            if let Some(n) = slot.filter(|n| held.contains(n)) {
                notes.push(format!("{open_as}: the dump found {k} opening its key slot {n}, which a token holds (a damaged dump): no keyslot of it is added"));
                continue;
            }
            if out.iter().any(|r| r.path == k) {
                continue;
            }
            let iterations = e
                .get("iterations")
                .and_then(Value::as_u64)
                .filter(|&i| (1000..=u64::from(u32::MAX)).contains(&i));
            let r = Recorded {
                path: k.to_string(),
                slot,
                iterations,
            };
            if let Some(at) = slot.and_then(|_| out.iter().position(|o| o.slot == slot)) {
                // Two files with the same bytes (a copy of one) open the
                // same slot: one key, given its slot once.
                let n = slot.unwrap_or_default();
                if prefer == Some(k) {
                    notes.push(format!("{open_as}: the dump found {} opening key slot {n}, the same key as {k}: it gets no slot of its own", out[at].path));
                    out[at] = r;
                } else {
                    notes.push(format!("{open_as}: the dump found {k} opening key slot {n}, the same key as {}: it gets no slot of its own", out[at].path));
                }
                continue;
            }
            out.push(r);
        }
        (out, notes)
    }

    /// The source's LUKS content C as the new passphrase's PBKDF cost is
    /// read from it (`luks_passphrase_keyslot`): without the keyslots
    /// the dump found a key file opening (`content.key_files`), and TAB's,
    /// the one crypttab's `key-slot=` names for its key file (given where
    /// GRUB reads /boot through it only: elsewhere the first keyslot's cost
    /// stays, audit A29), when another keyslot no token holds is left, so a
    /// key file's slot never lends its cost to the passphrase.  C itself
    /// with neither.  DMCRYPT, the slot of the key file OpenRC's dmcrypt
    /// opens it with (`dmcrypt_key`), is left out too, and before
    /// `key_files`' where those are all the others: the file in one of them
    /// holds the passphrase then (`gentoo-luks`: crypttab's key file for the
    /// root is the passphrase of both containers).
    pub(crate) fn passphrase_cost_view(&self, name: &str, c: &Value, tab: Option<u64>, dmcrypt: Option<u64>) -> Value {
        let (rec, _) = self.recorded_key_files(name, "", None);
        let own: Vec<u64> = tab.into_iter().chain(dmcrypt).collect();
        let files: Vec<u64> = rec.iter().filter_map(|r| r.slot).chain(own.iter().copied()).collect();
        Self::without_keyslots(c, &files)
            .or_else(|| dmcrypt.and_then(|_| Self::without_keyslots(c, &own)))
            .unwrap_or_else(|| c.clone())
    }

    /// The LUKS2 content VIEW without N, the keyslot of crypttab's key file,
    /// where the passphrase's cost would be read from it: the passphrase's
    /// comes after it.  Left out too: a keyslot whose key has another size,
    /// which isn't of the volume key (cryptsetup's --unbound, or a
    /// reencryption's), and one of PBKDF2 with too few iterations for a
    /// passphrase, a random key's (`too_cheap`).  None when the choice
    /// doesn't fall on N, or no keyslot is left that no token holds.  With
    /// GRUB reading /boot through it, the cheap ones stay where there are
    /// no others: whoever asks then has the cost measured.
    pub(crate) fn past_key_file(view: &Value, n: u64, grub: bool) -> Option<Value> {
        // DECISION(passphrase-keeps-its-own-cost): where crypttab's key file is in an earlier
        // keyslot than the passphrase, the new passphrase's keyslot costs what the next one did
        // that is dear enough for a passphrase. Alternative: what the first did, the key file's.
        // User, 2026-12-28.
        let file = Some(super::commands::luks_passphrase_keyslot(view)).filter(|k| k.get_u64_lenient("id") == Some(n))?;
        let pbkdf2 = |k: &Value| (k.get_str("kdf") == Some("pbkdf2")).then(|| k.get_u64_lenient("kdf_iterations")).flatten();
        let floor = pbkdf2(&file).filter(|_| !grub);
        let size = |k: &Value| k.get_u64_lenient("key_bits");
        let without = |out: &dyn Fn(&Value) -> bool| {
            let slots = view.get("keyslots").and_then(Value::as_array).into_iter().flatten();
            let ids: Vec<u64> = slots.filter(|k| out(k)).filter_map(|k| k.get_u64_lenient("id")).chain([n]).collect();
            Self::without_keyslots(view, &ids)
        };
        let other = |k: &Value| size(k) != size(&file);
        let cheap = |k: &Value| pbkdf2(k).is_some_and(|i| crate::lukskeys::too_cheap(i, floor));
        without(&|k| other(k) || cheap(k)).or_else(|| grub.then(|| without(&other)).flatten())
    }

    /// The LUKS2 content C without the keyslots FILES; None when there are
    /// none to leave out, or no keyslot is left that no token holds.
    fn without_keyslots(c: &Value, files: &[u64]) -> Option<Value> {
        if files.is_empty() {
            return None;
        }
        let held = crate::lukskeys::token_slots(c);
        let id = |k: &Value| k.get_u64_lenient("id");
        let slots = c.get("keyslots").and_then(Value::as_array)?;
        let kept: Vec<Value> = slots
            .iter()
            .filter(|k| !id(k).is_some_and(|i| files.contains(&i)))
            .cloned()
            .collect();
        if !kept.iter().any(|k| id(k).is_some_and(|i| !held.contains(&i))) {
            return None;
        }
        let mut v = c.clone();
        v.put("keyslots", Value::Arr(kept));
        Some(v)
    }

    /// For the LUKS container NAME (opened as `open_as`, its UUID `uuid`)
    /// that OpenRC's dmcrypt opens with a key file (`storage.dmcrypt`; not
    /// crypttab): the source's slot of that file, as the dump found it
    /// (`tabbed_key`), and, where it is LUKS1's first active one, the
    /// iterations of the passphrase's slot (`other_iterations`).  None
    /// without the record, or with one that doesn't fit: the plan of an older
    /// dump.
    pub(crate) fn dmcrypt_key(&self, name: &str, open_as: &str, uuid: Option<&str>) -> Option<(u64, Option<u64>)> {
        let k = self.layout.dmcrypt_entry(open_as, uuid)?.get_str("key_file")?;
        self.found_key(name, k)
    }

    /// The same for the key file crypttab gives it.  None where crypttab's
    /// `key-slot=` (PIN) names another slot than the record.
    pub(crate) fn crypttab_key(&self, name: &str, open_as: &str, uuid: Option<&str>, pin: Option<u64>) -> Option<(u64, Option<u64>)> {
        let e = self.layout.crypttab_entry(open_as, uuid).filter(|e| Self::keyctl_key(e).is_none())?;
        self.found_key(name, e.get_str("key_file")?).filter(|(n, _)| pin.is_none_or(|p| p == *n))
    }

    /// The slot that the dump found the key file K of the container NAME
    /// opening, and the record's `other_iterations`.
    fn found_key(&self, name: &str, k: &str) -> Option<(u64, Option<u64>)> {
        if !restorable_key_file(k) {
            return None;
        }
        let slot = self.tabbed_key(name, k, None, false)?.0?;
        let other = self
            .luks_content(name)?
            .at(&["crypttab_key_file", "other_iterations"])
            .and_then(Value::as_u64)
            .filter(|i| (1000..=u64::from(u32::MAX)).contains(i));
        Some((slot, other))
    }

    /// luksAddKey's options for the source's PBKDF cost of R's key slot:
    /// LUKS1, its PBKDF2 iterations (recorded with it); LUKS2, the
    /// keyslot's KDF, memory, threads, time or iterations and PBKDF2 hash
    /// (the header's own record, `content.keyslots`).  None that the dump
    /// doesn't give (cryptsetup's benchmark then).
    fn recorded_cost(&self, name: &str, r: &Recorded) -> Vec<String> {
        let Some(c) = self.luks_content(name) else {
            return vec![];
        };
        let Some(n) = r.slot else {
            return vec![];
        };
        if c.get("version").and_then(Value::as_str) == Some("1") {
            return r
                .iterations
                .map(|i| vec![format!("--pbkdf-force-iterations={i}")])
                .unwrap_or_default();
        }
        let Some(ks) = c
            .get("keyslots")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|k| k.get_u64_lenient("id") == Some(n))
        else {
            return vec![];
        };
        let Some(kdf) = ks
            .get("kdf")
            .and_then(Value::as_str)
            .filter(|k| matches!(*k, "pbkdf2" | "argon2i" | "argon2id"))
        else {
            return vec![];
        };
        let pos = |k: &str| ks.get_u64_lenient(k).filter(|&v| v > 0);
        let mut o = vec![format!("--pbkdf={kdf}")];
        if kdf == "pbkdf2" {
            if let Some(h) = ks
                .get("kdf_hash")
                .and_then(Value::as_str)
                .filter(|h| !h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            {
                o.push(format!("--hash={h}"));
            }
            if let Some(i) = pos("kdf_iterations") {
                o.push(format!("--pbkdf-force-iterations={i}"));
            }
        } else {
            if let Some(m) = pos("kdf_memory") {
                o.push(format!("--pbkdf-memory={m}"));
            }
            if let Some(p) = pos("kdf_cpus") {
                o.push(format!("--pbkdf-parallel={p}"));
            }
            if let Some(t) = pos("kdf_time") {
                o.push(format!("--pbkdf-force-iterations={t}"));
            }
        }
        o
    }

    /// The key slot and luksAddKey's cost options for crypttab's key file K
    /// (or OpenRC's dmcrypt's, where crypttab gives it none) of the LUKS
    /// container NAME, as the dump found them (`content.crypttab_key_file`).  None without that record, or with one
    /// of another file, of a slot the header hasn't or a token holds, or not
    /// crypttab's own `key-slot=` (PIN): `key_file_keyslot_cost`'s rule then.
    /// The slot is None where it isn't luksAddKey's to say: with PIN, which
    /// is said already, and where --key-file's key (GIVEN) made the
    /// container in the one slot the source had.
    pub(crate) fn tabbed_key(&self, name: &str, k: &str, pin: Option<u64>, given: bool) -> Option<(Option<u64>, Vec<String>)> {
        let c = self.luks_content(name)?;
        let e = c.get("crypttab_key_file").filter(|e| e.get("key_file").and_then(Value::as_str) == Some(k))?;
        let max = slots_of(c.get("version").and_then(Value::as_str).unwrap_or("2"));
        // DECISION(key-file-slot-as-source): the keyslot of crypttab's or dmcrypt's key file comes
        // back with its own number and cost. Alternative: cryptsetup's choice of number, and the
        // cheapest slot's cost. User, 2026-12-15.
        let slot = e
            .get("slot")
            .and_then(Value::as_u64)
            .filter(|n| *n < max && !crate::lukskeys::token_slots(c).contains(n) && pin.is_none_or(|p| p == *n))?;
        let r = Recorded {
            path: k.to_string(),
            slot: Some(slot),
            iterations: e
                .get("iterations")
                .and_then(Value::as_u64)
                .filter(|i| (1000..=u64::from(u32::MAX)).contains(i)),
        };
        // LUKS2's as `key_file_keyslot_cost` words it, the hash with it.
        let ks = c.get("keyslots").and_then(Value::as_array).into_iter().flatten().find(|k| k.get_u64_lenient("id") == Some(slot));
        let cost = match ks {
            Some(k) => super::commands::luks2_keyslot_cost(c, k),
            None => self.recorded_cost(name, &r),
        };
        let alone = given && self.source_open_keyslots(name).is_none_or(|n| n < 2);
        cost.iter()
            .any(|o| o.starts_with("--pbkdf-force-iterations="))
            .then(|| (Some(slot).filter(|_| pin.is_none() && !alone), cost))
    }

    /// What the plan says of where U comes from: `UntabbedKey::origin`,
    /// but dracut's `install_items` for a hook file on a dracut system
    /// (`MocaccinoOS`), whose key file isn't mkinitcpio's.
    pub(crate) fn untabbed_origin(&self, u: &UntabbedKey) -> String {
        if u.hook && self.hook_by_dracut() {
            "dracut's install_items, which carries it into the initramfs".to_string()
        } else {
            u.origin()
        }
    }

    /// The notes on the container NAME's `content.key_files` (the entries
    /// left out, and those beyond the one load adds, ADDED), for the plan;
    /// and on mkinitcpio's encrypt-hook file when the dump recorded others
    /// opening it but not that one.  Where dracut's file is `Refused` and
    /// the record has another, which `untabbed_key` takes (or notes), the
    /// refusal's note: never one asking to add dracut's file by hand.
    pub(crate) fn recorded_key_notes(&self, name: &str, open_as: &str, added: Option<&str>) -> Vec<String> {
        let (hook, refused) = match self.encrypt_hook_key(name, open_as) {
            Some(HookKey::Add(k)) => (Some(k), None),
            Some(HookKey::Refused(f, n)) => (None, Some((f, n))),
            _ => (None, None),
        };
        let (rec, mut notes) = self.recorded_key_files(name, open_as, hook.as_deref());
        if let Some((f, n)) = &refused {
            // `untabbed_key` said it only where the record had no other.
            if rec.iter().any(|r| &r.path != f) {
                notes.push(n.clone());
            }
        }
        let refused = refused.map(|(f, _)| f);
        for r in rec
            .iter()
            .filter(|r| added.is_some_and(|a| a != r.path) && refused.as_ref() != Some(&r.path))
        {
            notes.push(format!("{open_as}: the dump found {} opening it too, and load gives one key file per container its slot back: add it by hand if it's wanted (cryptsetup luksAddKey DEVICE {})", r.path, r.path));
        }
        if let Some(k) = hook.filter(|k| !rec.is_empty() && !rec.iter().any(|r| &r.path == k)) {
            if self.hook_by_dracut() {
                notes.push(format!("{open_as}: dracut's install_items carries {k}, but it isn't among the key files the dump found opening it: no keyslot of it is added"));
            } else {
                notes.push(format!("{open_as}: mkinitcpio's encrypt hook names {k} (FILES=), but it isn't among the key files the dump found opening it: no keyslot of it is added"));
            }
        }
        notes
    }

    /// The key file the LUKS container NAME (opened as OPEN_AS), which
    /// crypttab gives no key, gets a key slot of.  With no record
    /// (`content.key_files`: an older dump, or nothing opened), mkinitcpio's
    /// encrypt hook's (`encrypt_hook_key`), as before the record existed.
    /// With one, only a file it names: the hook's (mkinitcpio's, or
    /// dracut's `install_items` one), when it does, else the first, each
    /// with its recorded slot and cost; and only when the source had
    /// another keyslot no token holds beside it (the passphrase's), as the
    /// hook's needs too (dracut's: `dracut_key.opens`, not a count).  With
    /// dracut, the first is its `install_items` file when the record has
    /// it though `dracut_key` gives a note, and never that file where
    /// `opens` said false or null (`HookKey::Refused`: its note here only
    /// where the record has no other file, else `recorded_key_notes`'s);
    /// mkinitcpio's hook file is never preferred so (the record's first,
    /// as before).  A `Note` when one says why not; None when nothing
    /// applies.  The format and the boot stage ask
    /// the same, so they agree.  The caller has checked crypttab gives it
    /// no key.
    pub(crate) fn untabbed_key(&self, name: &str, open_as: &str) -> Option<Untabbed> {
        let hook = self.encrypt_hook_key(name, open_as);
        let hook_file = match &hook {
            Some(HookKey::Add(k)) => Some(k.as_str()),
            _ => None,
        };
        let (rec, _) = self.recorded_key_files(name, open_as, hook_file);
        let with = |path: String, hook: bool| {
            let r = rec.iter().find(|r| r.path == path);
            UntabbedKey {
                hook,
                recorded: r.is_some(),
                slot: r.and_then(|r| r.slot),
                cost: r.map(|r| self.recorded_cost(name, r)).unwrap_or_default(),
                path,
            }
        };
        match hook {
            Some(HookKey::Add(k)) if rec.is_empty() || rec.iter().any(|r| r.path == k) => {
                Some(Untabbed::Add(with(k, true)))
            }
            // The record without the hook's file as an `Add` (none, or a
            // note): the first, as before dracut's file was a candidate;
            // with dracut, its `install_items` file first when the record
            // has it (an `rd.luks.key=` one), unless the dump's own test of
            // it said no or wasn't sure (`Refused`): no record stands in
            // for that answer, which a dump warning gave.
            other => {
                let refused = match &other {
                    Some(HookKey::Refused(f, _)) => Some(f.as_str()),
                    _ => None,
                };
                let mut pool = rec.iter().filter(|r| Some(r.path.as_str()) != refused);
                let dracut_file = self
                    .layout
                    .encrypt_hook_key()
                    .filter(|(.., dracut)| *dracut)
                    .map(|(f, ..)| f);
                let pick = match dracut_file {
                    Some(f) => pool.clone().find(|r| r.path == f).or_else(|| pool.next()),
                    None => pool.next(),
                };
                match pick {
                    Some(r) => match self.source_open_keyslots(name) {
                        Some(n) if n >= 2 => Some(Untabbed::Add(with(r.path.clone(), false))),
                        n => Some(Untabbed::Note(format!(
                            "{open_as}: the dump found {} opening it, but the source's LUKS header had {} keyslot{} no token holds, so no passphrase's slot was beside the key file's: no keyslot of it is added, and the container gets the new passphrase alone, one keyslot as the source had",
                            r.path,
                            n.map_or_else(|| "no record of the".to_string(), |n| n.to_string()),
                            if n == Some(1) { "" } else { "s" },
                        ))),
                    },
                    None => match other {
                        Some(HookKey::Note(n) | HookKey::Refused(_, n)) => Some(Untabbed::Note(n)),
                        _ => None,
                    },
                }
            }
        }
    }

    /// The LUKS2 content C's keyslots that hold a token's own key
    /// (systemd-tpm2's, clevis's).  Not those of a token that only marks a
    /// passphrase's: deepin's, and cryptsetup's luks2-keyring (the
    /// passphrase it finds in the kernel's keyring opens the keyslot typed,
    /// too).  None when a token comes without its keyslots.
    fn token_key_slots(c: &Value) -> Option<Vec<u64>> {
        let mut held = Vec::new();
        for t in c.get("tokens").and_then(Value::as_array).into_iter().flatten() {
            let slots = t.get("keyslots").and_then(Value::as_array)?;
            if !t.get_str("type").is_some_and(|ty| [crate::deepin::TOKEN, "luks2-keyring"].contains(&ty)) {
                held.extend(slots.iter().filter_map(|k| k.as_u64().or_else(|| k.as_str()?.parse().ok())));
            }
        }
        Some(held)
    }

    /// How many of the keyslots in the source's LUKS header C a passphrase
    /// or key file opens: LUKS1's active ones, LUKS2's without a token's own
    /// key (`token_key_slots`) and that aren't a reencryption's.  None when
    /// the dump doesn't say, or has a token without its keyslots.
    ///
    /// Counted too, as the dump doesn't tell them apart: a LUKS1 keyslot
    /// clevis bound (luksmeta says so, in the header's gap, which the dump
    /// doesn't record), a LUKS2 one made with --unbound (it opens no data),
    /// and, where a reencryption was interrupted, the second keyslot of a
    /// passphrase, for the new volume key.
    fn typed_or_file_keyslots(c: &Value) -> Option<u64> {
        if c.get("version").and_then(Value::as_str) == Some("1") {
            return c.get_u64_lenient("keyslots_active");
        }
        let held = Self::token_key_slots(c)?;
        let slots = c.get("keyslots").and_then(Value::as_array)?;
        let open = slots
            .iter()
            .filter(|k| k.get_str("type") != Some("reencrypt"))
            .filter(|k| k.get_u64_lenient("id").is_some_and(|i| !held.contains(&i)))
            .count();
        Some(open as u64)
    }

    /// How many of M's source keyslots a note says already don't come back,
    /// each by its key file: crypttab's behind a link, deepin's
    /// (`deepin_key_files`), and the recorded ones beside the one that gets
    /// its slot back (`recorded_key_notes`), by their slots, but for a slot
    /// that isn't counted at all (`token_key_slots`).
    fn keyslots_said(&self, m: &MadeAnew, c: &Value) -> u64 {
        if m.tabbed {
            let deepin = super::deepin::of(&self.layout.v).is_some()
                && self
                    .layout
                    .crypttab_entry(&m.open_as, c.get_str("uuid"))
                    .and_then(|e| e.get_str("key_file"))
                    .is_some_and(restorable_key_file);
            return u64::from(m.link_said || deepin);
        }
        let max = slots_of(c.get_str("version").unwrap_or("2"));
        let held = Self::token_key_slots(c).unwrap_or_default();
        let files: std::collections::BTreeSet<u64> = c
            .get("key_files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| e.get("slot").and_then(Value::as_u64))
            .filter(|n| *n < max && !held.contains(n) && m.slot != Some(*n))
            .collect();
        files.len() as u64
    }

    /// A note for each LUKS container made anew whose source header had
    /// more keyslots a passphrase or key file opens than come back: the one
    /// passphrase's, and the key file's the boot stage adds
    /// (`key_files_added`; so after it).  At most those: the key file may
    /// be refused then, or be the passphrase itself.  None where the dump
    /// doesn't say how many there were, or other notes account for them all
    /// (`keyslots_said`), nor with none back: a crypttab key file and no
    /// --key-file where the boot stage adds none is refused (ostree.rs).
    /// A note only: nothing load does goes by it.
    pub(crate) fn lost_keyslot_notes(&mut self) {
        for m in std::mem::take(&mut self.luks_anew) {
            let Some(c) = self.luks_content(&m.name) else {
                continue;
            };
            let Some(had) = Self::typed_or_file_keyslots(c) else {
                continue;
            };
            let file = self.key_files_added.get(&m.name);
            let back = u64::from(m.passphrase.is_some()) + u64::from(file.is_some());
            if back == 0 || had <= back + self.keyslots_said(&m, c) {
                continue;
            }
            // DECISION(luks-keyslots-note): keyslots that don't come back are only counted in a
            // note. Alternative: refuse, or ask for each passphrase. User, 2026-12-27.
            let whose: Vec<String> = m
                .passphrase
                .map(str::to_string)
                .into_iter()
                .chain(file.map(|k| format!("the key file {k}")))
                .collect();
            let come = match (back, file) {
                (1, None) => "only 1 comes back".to_string(),
                (1, Some(_)) => "at most 1 comes back".to_string(),
                _ => format!("at most {back} come back"),
            };
            let dev = c
                .get_str("uuid")
                .filter(|u| crate::stick::is_uuid(u))
                .map_or_else(|| "DEVICE".to_string(), |u| format!("/dev/disk/by-uuid/{u}"));
            let luks1 = c.get_str("version") == Some("1");
            // GRUB before 2.14 opens no argon2 keyslot, luksAddKey's default:
            // PBKDF2, wherever load gives its own passphrase's that (LUKS1
            // has no other).
            let pbkdf = if m.grub && !luks1 { "--pbkdf=pbkdf2 " } else { "" };
            // Not where load would refuse the kept header.
            let keep = if luks1 || !kept_header_requirements(c).0.is_empty() {
                String::new()
            } else {
                format!(". A backup whose dump used --keep-luks-header {} brings them all back", m.called)
            };
            let text = format!(
                "{}: the source's LUKS header had {had} keyslots a passphrase or key file opens, and {come} ({}): any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey {pbkdf}{dev}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell{keep}",
                m.open_as,
                whose.join(" and "),
            );
            self.coded_note(
                Note::new(NoteCode::LuksKeyslotsLost, text)
                    .with("dev", m.called.as_str())
                    .with("keyslots", had)
                    .with("back", back),
            );
        }
    }

    /// Whether the dump recorded a key file opening the container NAME.
    pub(crate) fn has_recorded_key_files(&self, name: &str) -> bool {
        self.luks_content(name)
            .and_then(|c| c.get("key_files"))
            .and_then(Value::as_array)
            .is_some_and(|l| !l.is_empty())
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
