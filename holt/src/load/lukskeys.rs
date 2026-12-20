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
//! opened nothing), no slot added.  The record's slot number is kept: the
//! key file goes back in the source's slot (`--key-slot`), the passphrase
//! in the lowest other one (the temporary key in the highest, out of
//! their way), and the key file's slot gets the source's PBKDF cost (LUKS1:
//! its iterations, which the dump read from the header; LUKS2: its
//! keyslot's KDF, memory, threads and time), as the passphrase's does.

use super::commands::{Builder, HookKey, restorable_key_file};
use super::shell_quote;
use crate::json::Value;

/// A key file to give a key slot of its own in a container crypttab gives
/// no key: mkinitcpio's encrypt-hook file, or one the dump recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UntabbedKey {
    /// The file's path in the restored tree.
    pub path: String,
    /// mkinitcpio's encrypt hook names it (FILES=).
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
/// are the source's.
pub(crate) fn slots_around(n: u64, max: u64, given: bool) -> (Option<u64>, Option<u64>) {
    let lowest = |not: &[u64]| (0..max).find(|i| !not.contains(i));
    if given {
        (lowest(&[n]).filter(|&p| p != 0), None)
    } else {
        let t = (0..max).rev().find(|&i| i != n);
        (t, t.and_then(|t| lowest(&[n, t])))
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
    /// file is a path the restore brings back and whose slot the LUKS
    /// version has, the first per slot; and a note (OPEN_AS's) for each
    /// left out.  Empty for a dump without the field.
    fn recorded_key_files(&self, name: &str, open_as: &str) -> (Vec<Recorded>, Vec<String>) {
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
        for e in list {
            let Some(k) = e.get("key_file").and_then(Value::as_str) else {
                notes.push(format!("{open_as}: an entry of the dump's key_files for it names no key file (a damaged dump): left out"));
                continue;
            };
            if !restorable_key_file(k) {
                notes.push(format!("{open_as}: the dump found {k:?} opening it, which isn't a file the restore brings back (an absolute path in the restored tree): no keyslot of it is added"));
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
            if out.iter().any(|r| r.path == k) {
                continue;
            }
            if slot.is_some() && out.iter().any(|r| r.slot == slot) {
                notes.push(format!("{open_as}: the dump found {k} opening key slot {}, which another key file it names opened (a damaged dump): no keyslot of it is added", slot.unwrap_or_default()));
                continue;
            }
            let iterations = e
                .get("iterations")
                .and_then(Value::as_u64)
                .filter(|&i| (1000..=u64::from(u32::MAX)).contains(&i));
            out.push(Recorded {
                path: k.to_string(),
                slot,
                iterations,
            });
        }
        (out, notes)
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

    /// The notes on the container NAME's `content.key_files` (the entries
    /// left out, and those beyond the one load adds), for the plan.
    pub(crate) fn recorded_key_notes(&self, name: &str, open_as: &str, added: Option<&str>) -> Vec<String> {
        let (rec, mut notes) = self.recorded_key_files(name, open_as);
        for r in rec.iter().filter(|r| Some(r.path.as_str()) != added) {
            notes.push(format!("{open_as}: the dump found {} opening it too, and load gives one key file per container its slot back: add it by hand if it's wanted (cryptsetup luksAddKey DEVICE {})", r.path, r.path));
        }
        notes
    }

    /// The key file the LUKS container NAME (opened as OPEN_AS), which
    /// crypttab gives no key, gets a key slot of: mkinitcpio's encrypt
    /// hook's (`encrypt_hook_key`), else the first the dump recorded
    /// opening it (`content.key_files`), with the recorded slot and cost
    /// (either way, when the dump recorded that file).  A `Note` when the
    /// hook's says why not and nothing is recorded; None when neither
    /// applies.  The format and the boot stage ask the same, so they
    /// agree.  The caller has checked crypttab gives it no key.
    pub(crate) fn untabbed_key(&self, name: &str, open_as: &str) -> Option<Untabbed> {
        let (rec, _) = self.recorded_key_files(name, open_as);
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
        match self.encrypt_hook_key(name, open_as) {
            Some(HookKey::Add(k)) => Some(Untabbed::Add(with(k, true))),
            other => match rec.first() {
                Some(r) => Some(Untabbed::Add(with(r.path.clone(), false))),
                None => match other {
                    Some(HookKey::Note(n)) => Some(Untabbed::Note(n)),
                    _ => None,
                },
            },
        }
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
        assert_eq!(slots_around(1, 8, true), (None, None));
        assert_eq!(slots_around(1, 8, false), (Some(7), Some(0)));
        assert_eq!(slots_around(1, 32, false), (Some(31), Some(0)));
        // The key file in slot 0: the passphrase goes to 1.
        assert_eq!(slots_around(0, 8, true), (Some(1), None));
        assert_eq!(slots_around(0, 8, false), (Some(7), Some(1)));
        // The key file in the last slot: the temporary key below it.
        assert_eq!(slots_around(7, 8, false), (Some(6), Some(0)));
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
