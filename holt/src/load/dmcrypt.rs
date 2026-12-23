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

impl Builder<'_> {
    /// Problems and notes of `storage.dmcrypt`'s entries (above).
    pub(crate) fn dmcrypt_problems(&mut self) {
        let Some(d) = self
            .layout
            .v
            .at(&["storage", "dmcrypt"])
            .filter(|v| !v.is_null())
        else {
            return;
        };
        for l in d
            .get("other_lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.notes.push(format!("/etc/conf.d/dmcrypt: {l:?} isn't a plain setting bko-holt reads (dmcrypt runs each line as shell): restored as it is, not checked"));
        }
        let entries: Vec<Value> = d
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for e in &entries {
            self.dmcrypt_entry(e);
        }
    }

    fn dmcrypt_entry(&mut self, e: &Value) {
        let name = st(e, "name").unwrap_or_default();
        let swap = st(e, "type").as_deref() == Some("swap");
        let what = format!(
            "/etc/conf.d/dmcrypt's {}={name}",
            if swap { "swap" } else { "target" }
        );
        if name.is_empty() {
            self.problems.push(format!("{what}: an entry with no name; the restored dmcrypt service can't open it"));
            return;
        }
        if let Some(f) = st(e, "loop_file") {
            self.problems.push(format!("{what} opens the loop file {f}, which bko-holt load doesn't make"));
            return;
        }
        if let Some(h) = st(e, "header") {
            self.problems.push(format!("{what} has a detached LUKS header ({h}), which bko-holt load doesn't make"));
            return;
        }
        let Some(dev) = st(e, "device") else {
            self.problems.push(format!("{what} names no source=: bko-holt load can't tell which device it opens"));
            return;
        };
        let Some(r) = st(e, "resolves_to") else {
            self.problems.push(format!("{what} opens {dev}, which is on none of the layout's disks: the restored dmcrypt service would wait for a device the restore doesn't make"));
            return;
        };
        if self.names.dev(&r).is_none() {
            self.problems.push(format!("{what} opens {dev} ({r}), which this restore doesn't make"));
            return;
        }
        let open_on_r = self.layout.arr(&["storage", "dm_devices"]).iter().any(|dm| {
            dm.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                && dm
                    .get("slaves")
                    .and_then(Value::as_array)
                    .is_some_and(|s| s.iter().any(|x| x.as_str() == Some(r.as_str())))
        });
        if !swap && !open_on_r {
            self.problems.push(format!("{what} opens {dev} ({r}), which wasn't open when the dump was made: neither its container nor what's in it was read or backed up"));
            return;
        }
        // No key=: a passphrase at boot, or (swap=) dmcrypt's default
        // `-d /dev/urandom` (Layout::random_key_crypt).
        let Some(key) = st(e, "key_file") else {
            return;
        };
        let mode = st(e, "key_mode").unwrap_or_else(|| "reg".into());
        let path = st(e, "key_path").unwrap_or_else(|| key.clone());
        let gpg = mode == "gpg";
        if !gpg && mode != "reg" {
            self.problems.push(format!("{what}: its key={key} ends in the key mode {mode:?}, which dmcrypt refuses (it knows only gpg and reg; a key on a removable device is remdev='s): the source's dmcrypt didn't open {dev} with it, nor would the restored one"));
            return;
        }
        // The format stage asks for --key-file (key_file_unrestorable:
        // key_file is `PATH:REMDEV` or `PATH:gpg`): the keyslot is the
        // key's, not the file's bytes.
        if let Some(on) = st(e, "remdev") {
            let k = if gpg { "the decrypted key" } else { "the key" };
            self.notes.push(format!("{what}: its key {path} is read from the removable device {on} (remdev=), which the restore neither reads nor makes: the container is made with --key-file's key, which must be {k} that file on {on} holds"));
            return;
        }
        if gpg {
            self.notes.push(format!("{what}: its key file {path} is gpg-encrypted; the container is made with --key-file's key, which must be the decrypted key, and the restored file stays as it was"));
        }
        // A random key (swap) or a raw key device: nothing to restore.
        // Another path the restore doesn't bring back: the format stage's
        // key_file_unrestorable.
        if !restorable_key_file(&path) {
            return;
        }
        if e.get("key_present").and_then(Value::as_bool) == Some(false) {
            self.problems.push(format!("{what}: its key file {path} wasn't there when the dump was made, so it isn't in the backup and the restored system couldn't open {dev}"));
            return;
        }
        if !self.in_backup(&path) {
            self.problems.push(format!("{what}: its key file {path} is on a mount that isn't in the backup, so the restored system couldn't open {dev}"));
        }
    }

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
