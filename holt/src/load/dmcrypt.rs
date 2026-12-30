//! OpenRC's dmcrypt service (sys-fs/cryptsetup's `/etc/init.d/dmcrypt`,
//! Gentoo's and Alpine's): the volumes /etc/conf.d/dmcrypt opens after the
//! initramfs, as the dump read them (`storage.dmcrypt`,
//! docs/design/gentoo-finish.md GF6a).
//!
//! The format and boot stages already treat each entry as a crypttab line
//! (`Layout::crypttab_entry`): its container is made with a temporary key
//! and its restored key file gets a keyslot.  What this adds is the check
//! that each entry can open on the restored system: its source= is a
//! device the layout has and restores (and, for a `target=`, the LUKS
//! container the dump saw open, so its contents are in the backup), and
//! its key file was there and is in the backup.  An entry that names what
//! the restore doesn't make is a problem, not a boot that waits at
//! dmcrypt's prompt.

use super::commands::{Builder, restorable_key_file};
use crate::json::Value;

fn st(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Whether PREFIX is P or a directory above it.
fn under(p: &str, prefix: &str) -> bool {
    prefix == "/"
        || p == prefix
        || p.strip_prefix(prefix).is_some_and(|r| r.starts_with('/'))
}

/// Whether E is a `swap=` entry, on which dmcrypt runs mkswap at every start.
fn is_swap(e: &Value) -> bool {
    e.get_str("type") == Some("swap")
}

impl Builder<'_> {
    /// Problems and notes of `storage.dmcrypt`'s entries (above), and a note
    /// for each line that isn't a setting dump knows.
    pub(crate) fn dmcrypt_problems(&mut self) {
        let layout = self.layout;
        let other_lines = layout.arr(&["storage", "dmcrypt", "other_lines"]);
        for line in other_lines.iter().filter_map(Value::as_str) {
            self.notes.push(format!("/etc/conf.d/dmcrypt: {line:?} isn't a plain setting bko-holt reads (dmcrypt runs each line as shell): restored as it is, not checked"));
        }
        for e in layout.arr(&["storage", "dmcrypt", "entries"]) {
            self.dmcrypt_entry(e);
        }
    }

    /// What is wrong with the entry E: its device first, then its key.  Only
    /// the first problem is said.
    fn dmcrypt_entry(&mut self, e: &Value) {
        // autorewritten
        let what = format!(
            "/etc/conf.d/dmcrypt's {}={}",
            if is_swap(e) { "swap" } else { "target" },
            e.get_str("name").unwrap_or_default()
        );
        let checked = self
            .dmcrypt_entry_device(&what, e)
            .and_then(|dev| self.dmcrypt_entry_key(&what, dev, e));
        if let Err(problem) = checked {
            self.problems.push(problem);
        }
    }

    /// The source= of the entry E (WHAT in messages), or why the restored
    /// system couldn't open it, whatever its key.
    fn dmcrypt_entry_device<'e>(&self, what: &str, e: &'e Value) -> Result<&'e str, String> {
        // autorewritten
        if e.get_str("name").unwrap_or_default().is_empty() {
            return Err(format!(
                "{what}: an entry with no name; the restored dmcrypt service can't open it"
            ));
        }
        if let Some(file) = e.get_str("loop_file") {
            return Err(format!(
                "{what} opens the loop file {file}, which bko-holt load doesn't make"
            ));
        }
        if let Some(header) = e.get_str("header") {
            return Err(format!(
                "{what} has a detached LUKS header ({header}), which bko-holt load doesn't make"
            ));
        }
        let Some(dev) = e.get_str("device") else {
            return Err(format!(
                "{what} names no source=: bko-holt load can't tell which device it opens"
            ));
        };
        let Some(resolved) = e.get_str("resolves_to") else {
            return Err(format!(
                "{what} opens {dev}, which is on none of the layout's disks: the restored dmcrypt service would wait for a device the restore doesn't make"
            ));
        };
        if self.names.dev(resolved).is_none() {
            return Err(format!(
                "{what} opens {dev} ({resolved}), which this restore doesn't make"
            ));
        }
        // The dump saw a dm-crypt volume open on that device.
        let mut dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        let was_open = dms.any(|dm| {
            let slaves = dm.arr_at(&["slaves"]);
            dm.str_at(&["dm", "target"]) == Some("crypt")
                && slaves.iter().any(|s| s.as_str() == Some(resolved))
        });
        if !is_swap(e) && !was_open {
            return Err(format!(
                "{what} opens {dev} ({resolved}), which wasn't open when the dump was made: neither its container nor what's in it was read or backed up"
            ));
        }
        Ok(dev)
    }

    /// Notes on the key of the entry E (WHAT in messages), which opens DEV, or
    /// why the restored system couldn't open DEV with it.  Ok also where there
    /// is nothing to check: no key=, or no file that the restore brings back.
    fn dmcrypt_entry_key(&mut self, what: &str, dev: &str, e: &Value) -> Result<(), String> {
        // autorewritten
        // No key=: a passphrase at boot, or (swap=) dmcrypt's default
        // `-d /dev/urandom` (Layout::random_key_crypt).
        let Some(key) = e.get_str("key_file") else {
            return Ok(());
        };
        let path = e.get_str("key_path").unwrap_or(key);
        let is_gpg = match e.get_str("key_mode").unwrap_or("reg") {
            "reg" => false,
            "gpg" => true,
            mode => {
                return Err(format!(
                    "{what}: its key={key} ends in the key mode {mode:?}, which dmcrypt refuses (it knows only gpg and reg; a key on a removable device is remdev='s): the source's dmcrypt didn't open {dev} with it, nor would the restored one"
                ));
            }
        };
        // With remdev= or gpg, the format stage asks for --key-file
        // (key_file_unrestorable: key_file is `PATH:REMDEV` or `PATH:gpg`):
        // the keyslot is the key's, not the file's bytes.
        if let Some(on) = e.get_str("remdev") {
            let which_key = if is_gpg {
                "the decrypted key"
            } else {
                "the key"
            };
            self.notes.push(format!("{what}: its key {path} is read from the removable device {on} (remdev=), which the restore neither reads nor makes: the container is made with --key-file's key, which must be {which_key} that file on {on} holds"));
            return Ok(());
        }
        if is_gpg {
            self.notes.push(format!("{what}: its key file {path} is gpg-encrypted; the container is made with --key-file's key, which must be the decrypted key, and the restored file stays as it was"));
        }
        // A random key (swap) or a raw key device: nothing to restore.
        // Another path the restore doesn't bring back: the format stage's
        // key_file_unrestorable.
        if !restorable_key_file(path) {
            return Ok(());
        }
        if e.get_bool("key_present") == Some(false) {
            return Err(format!(
                "{what}: its key file {path} wasn't there when the dump was made, so it isn't in the backup and the restored system couldn't open {dev}"
            ));
        }
        if !self.in_backup(path) {
            return Err(format!(
                "{what}: its key file {path} is on a mount that isn't in the backup, so the restored system couldn't open {dev}"
            ));
        }
        Ok(())
    }
}

impl Builder<'_> {
    /// Whether the file P is in the backup: the mount it's on (the
    /// longest mount point above it) is a backup source; with no mounts
    /// recorded, a backup source above it.
    fn in_backup(&self, p: &str) -> bool {
        let sources: Vec<String> = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter_map(|b| st(b, "path"))
            .collect();
        let on = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter_map(|m| st(m, "target"))
            .filter(|t| under(p, t))
            .max_by_key(String::len);
        match on {
            Some(t) => sources.contains(&t),
            None => sources.iter().any(|s| under(p, s)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::under;

    #[test]
    fn under_is_by_component() {
        assert!(under("/etc/keys/a.key", "/"));
        assert!(under("/etc/keys/a.key", "/etc"));
        assert!(under("/etc", "/etc"));
        assert!(!under("/etcetera/a", "/etc"));
        assert!(!under("/etc", "/etc/keys"));
    }
}
