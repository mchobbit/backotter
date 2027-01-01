//! `OpenRC`'s dmcrypt service (sys-fs/cryptsetup's `/etc/init.d/dmcrypt`,
//! Gentoo's and Alpine's): the volumes /etc/conf.d/dmcrypt opens after the
//! initramfs, as the dump read them (`storage.dmcrypt`,
//! docs/design/gentoo-finish.md `GF6a`).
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

/// Whether PREFIX is P or a directory above it.
fn under(p: &str, prefix: &str) -> bool {
    prefix == "/"
        || p.strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

impl Builder<'_> {
    /// Whether the file P is in the backup: the mount it's on (the
    /// longest mount point above it) is a backup source; with no mount
    /// recorded above it, a backup source is above it.
    fn in_backup(&self, p: &str) -> bool {
        // autorewritten
        let storage = |list| self.layout.arr(&["storage", list]).iter();
        let mut sources = storage("backup_sources").filter_map(|b| b.get_str("path"));
        let mounts = storage("mounts").filter_map(|m| m.get_str("target"));
        let above = mounts.filter(|at| under(p, at));
        match above.max_by_key(|at| at.len()) {
            Some(mount) => sources.any(|s| s == mount),
            None => sources.any(|s| under(p, s)),
        }
    }
}

/// Whether E is a `swap=` entry, on which dmcrypt runs mkswap at every start.
fn is_swap(e: &Value) -> bool {
    e.get_str("type") == Some("swap")
}

impl Builder<'_> {
    /// Problems and notes of `storage.dmcrypt`'s entries (above), and a note
    /// for each line that isn't a setting dump knows, or whose volume it doesn't.
    pub(crate) fn dmcrypt_problems(&mut self) {
        let layout = self.layout;
        let other_lines = layout.arr(&["storage", "dmcrypt", "other_lines"]);
        for line in other_lines.iter().filter_map(Value::as_str) {
            self.notes.push(format!("/etc/conf.d/dmcrypt: {line:?} isn't a plain setting, or bko-holt can't tell which volume it is for (dmcrypt runs each line as shell): restored as it is, not checked, and a key file it names gets no keyslot"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{Parsed, commands, layout::Layout, parse_args, target::Mapping};

    /// JSON written with ' for ".
    fn json(text: &str) -> Value {
        crate::json::parse(&text.replace('\'', "\"")).unwrap()
    }

    /// A dump of vda: vda1 with `/`, and vda2, a LUKS container that was
    /// open as dm-0.  EDITS ("KEY JSON; KEY JSON") change its `storage`; a
    /// key without JSON is taken away.
    fn dump(edits: &str) -> Value {
        // autorewritten
        let storage = "{
            'disks': [{'name': 'vda', 'size_bytes': 20971520, 'logical_sector_size': 512,
                'table': {'type': 'dos', 'id': '0x122b88eb'},
                'partitions': [
                    {'name': 'vda1', 'number': 1, 'type': '0x83', 'start_lba': 2048,
                     'sectors': 16384, 'content': {'type': 'ext4', 'uuid': 'aa-11'}},
                    {'name': 'vda2', 'number': 2, 'type': '0x83', 'start_lba': 18432,
                     'sectors': 16384, 'content': {'type': 'crypto_LUKS', 'uuid': 'bb-22'}}]}],
            'dm_devices': [{'name': 'dm-0', 'slaves': ['vda2'],
                'dm': {'dm_name': 'data', 'target': 'crypt'}}],
            'mounts': [{'target': '/', 'source': '/dev/vda1', 'fstype': 'ext4'}],
            'backup_sources': [{'path': '/'}]}";
        let mut v =
            json("{'format': 'bko-holt', 'schema': 1, 'os': {'id': 'debian', 'version_id': '13'}}");
        v.put("storage", edited(storage, edits));
        v
    }

    /// BASE, an object, changed by EDITS as `dump` says.
    fn edited(base: &str, edits: &str) -> Value {
        // autorewritten
        let mut v = json(base);
        for edit in edits.split("; ").filter(|e| !e.is_empty()) {
            match (&mut v, edit.split_once(' ')) {
                (object @ Value::Obj(_), Some((key, new))) => object.put(key, json(new)),
                (Value::Obj(keys), None) => keys.retain(|(k, _)| k != edit),
                _ => panic!("{edit}: nothing to put it in"),
            }
        }
        v
    }

    /// An entry that opens vda2 with a key file, and nothing to say of it.
    fn entry(edits: &str) -> Value {
        let base = "{'name': 'data', 'type': 'target', 'device': 'UUID=bb-22',
            'resolves_to': 'vda2', 'key_file': '/etc/keys/data.key',
            'key_path': '/etc/keys/data.key', 'key_mode': 'reg', 'key_present': true}";
        edited(base, edits)
    }

    /// What the plan of the dump V says of /etc/conf.d/dmcrypt: the
    /// problems, each after "P ", then the notes, each after "N ".  (The plan
    /// has two lists: which of a problem and a note came first isn't seen.)
    fn said_of(v: Value) -> Vec<String> {
        // autorewritten
        let Ok(Parsed::Run(options)) = parse_args(&["l.json".to_string()]) else {
            panic!("the options")
        };
        let mapping = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        };
        let b = commands::build(&Layout::from_json(v).unwrap(), &options, &mapping);
        let problems = b.problems.iter().map(|p| ("P", p));
        let all = problems.chain(b.notes.iter().map(|n| ("N", n)));
        let own = all.filter(|(_, x)| x.starts_with("/etc/conf.d/dmcrypt"));
        own.map(|(kind, x)| format!("{kind} {x}")).collect()
    }

    /// `said_of` the dump with STORAGE's edits and `storage.dmcrypt` DMCRYPT.
    fn said(storage: &str, dmcrypt: Value) -> Vec<String> {
        let mut v = dump(storage);
        v.get_mut("storage").unwrap().put("dmcrypt", dmcrypt);
        said_of(v)
    }

    fn entries(all: Vec<Value>) -> Value {
        crate::json::Obj::new().set("entries", all).build()
    }

    /// One entry each: STORAGE's edits, the entry's, and all that is said.
    #[track_caller]
    fn each_says(cases: &[(&str, &str, &[&str])]) {
        for (storage, edits, want) in cases {
            let got = said(storage, entries(vec![entry(edits)]));
            assert_eq!(got, *want, "{storage} | {edits}");
        }
    }

    #[test]
    fn under_is_by_component() {
        // autorewritten
        for (p, prefix, is) in [
            ("/etc/keys/a.key", "/", true),
            ("/etc/keys/a.key", "/etc", true),
            ("/etc/keys/a.key", "/etc/keys", true),
            ("/etc", "/etc", true),
            ("/", "/", true),
            ("etc", "/", true),
            ("/etc/", "/etc/", true),
            ("/etc//a", "/etc/", true),
            ("", "", true),
            ("/etc", "", true),
            ("etc", "", false),
            ("/etcetera/a", "/etc", false),
            ("/etc/keys", "/etc/", false),
            ("/etc", "/etc/keys", false),
            ("/", "/etc", false),
            ("/usr/etc", "/etc", false),
        ] {
            assert_eq!(under(p, prefix), is, "{p:?} {prefix:?}");
        }
    }

    #[test]
    fn nothing_to_say() {
        // autorewritten
        assert_eq!(said_of(dump("")), [""; 0]);
        for dmcrypt in [
            "null",
            "[]",
            "'entries'",
            "{}",
            "{'entries': null, 'other_lines': null}",
            "{'entries': {'name': ''}, 'other_lines': 'x=$(y)'}",
        ] {
            assert_eq!(said("", json(dmcrypt)), [""; 0], "{dmcrypt}");
        }
        each_says(&[("", "", &[])]);
    }

    #[test]
    fn lines_come_before_entries_each_in_order() {
        // autorewritten
        let line = |l: &str| {
            format!(
                "N /etc/conf.d/dmcrypt: {l} isn't a plain setting, or bko-holt can't tell which volume it is for (dmcrypt runs each line as shell): restored as it is, not checked, and a key file it names gets no keyslot"
            )
        };
        let swap = "name 'z'; type 'swap'; key_mode 'gpg'";
        let mut dmcrypt = entries(vec![
            entry(swap),
            json("7"),
            entry("name 'y'; loop_file '/f'"),
        ]);
        dmcrypt.put("other_lines", json("['b=$(x)', 7, 'a\\\\é']"));
        assert_eq!(
            said("", dmcrypt),
            [
                "P /etc/conf.d/dmcrypt's target=: an entry with no name; the restored dmcrypt service can't open it",
                "P /etc/conf.d/dmcrypt's target=y opens the loop file /f, which bko-holt load doesn't make",
                &line("\"b=$(x)\""),
                &line("\"a\\\\é\""),
                "N /etc/conf.d/dmcrypt's swap=z: its key file /etc/keys/data.key is gpg-encrypted; the container is made with --key-file's key, which must be the decrypted key, and the restored file stays as it was",
            ]
        );
    }

    #[test]
    fn sources_the_restore_does_not_make() {
        // autorewritten
        let no_name = "P /etc/conf.d/dmcrypt's target=: an entry with no name; the restored dmcrypt service can't open it";
        let no_swap_name = "P /etc/conf.d/dmcrypt's swap=: an entry with no name; the restored dmcrypt service can't open it";
        let loop_file = "P /etc/conf.d/dmcrypt's target=data opens the loop file /img, which bko-holt load doesn't make";
        let header = "P /etc/conf.d/dmcrypt's swap=data has a detached LUKS header (/hdr), which bko-holt load doesn't make";
        let no_source = "P /etc/conf.d/dmcrypt's target=data names no source=: bko-holt load can't tell which device it opens";
        let no_disk = "P /etc/conf.d/dmcrypt's target=data opens UUID=bb-22, which is on none of the layout's disks: the restored dmcrypt service would wait for a device the restore doesn't make";
        let not_made = "P /etc/conf.d/dmcrypt's target=data opens UUID=bb-22 (sdz1), which this restore doesn't make";
        let swap_not_made = not_made.replace("target=", "swap=");
        each_says(&[
            ("", "name", &[no_name]),
            ("", "name 7", &[no_name]),
            ("", "name ''; loop_file '/img'", &[no_name]),
            ("", "name ''; type 'swap'", &[no_swap_name]),
            ("", "name ''; type 'Swap'", &[no_name]),
            ("", "name ''; type", &[no_name]),
            // The first reason alone, and none after it.
            (
                "",
                "loop_file '/img'; header '/hdr'; key_present false",
                &[loop_file],
            ),
            ("", "type 'swap'; header '/hdr'; device", &[header]),
            ("", "loop_file null; header 7", &[]),
            ("", "device; resolves_to", &[no_source]),
            ("", "device 7", &[no_source]),
            ("", "resolves_to null", &[no_disk]),
            ("", "resolves_to 7; key_present false", &[no_disk]),
            // (Nor was it open, nor is its key file there.)
            ("", "resolves_to 'sdz1'; key_present false", &[not_made]),
            ("", "type 'swap'; resolves_to 'sdz1'", &[&swap_not_made]),
        ]);
    }

    #[test]
    fn a_target_must_have_been_open() {
        // autorewritten
        let shut = |on: &str| {
            format!(
                "P /etc/conf.d/dmcrypt's target=data opens UUID=bb-22 ({on}), which wasn't open when the dump was made: neither its container nor what's in it was read or backed up"
            )
        };
        let (vda, vda1, vda2) = (&*shut("vda"), &*shut("vda1"), &*shut("vda2"));
        let linear = "{'name': 'dm-1', 'slaves': ['vda2'], 'dm': {'target': 'linear'}}";
        let on_vda1 = "{'name': 'dm-0', 'slaves': ['vda1'], 'dm': {'target': 'crypt'}}";
        let on_both = "{'name': 'dm-0', 'slaves': ['vda1', 'vda2'], 'dm': {'target': 'crypt'}}";
        let on_text = "{'name': 'dm-0', 'slaves': 'vda2', 'dm': {'target': 'crypt'}}";
        each_says(&[
            ("", "resolves_to 'vda'", &[vda]),
            ("", "resolves_to 'vda1'; key_present false", &[vda1]),
            ("", "resolves_to 'vda1'; type 'swap'", &[]),
            ("dm_devices", "", &[vda2]),
            ("dm_devices []", "type 'swap'", &[]),
            (&format!("dm_devices [{linear}]"), "", &[vda2]),
            (&format!("dm_devices [{on_vda1}]"), "", &[vda2]),
            // Neither of the two is a dm-crypt volume on vda2.
            (&format!("dm_devices [{linear}, {on_vda1}]"), "", &[vda2]),
            (&format!("dm_devices [{on_text}]"), "", &[vda2]),
            (&format!("dm_devices [{linear}, {on_both}]"), "", &[]),
        ]);
    }

    #[test]
    fn key_modes_and_removable_devices() {
        // autorewritten
        let bad = |key: &str, mode: &str| {
            format!(
                "P /etc/conf.d/dmcrypt's target=data: its key={key} ends in the key mode {mode}, which dmcrypt refuses (it knows only gpg and reg; a key on a removable device is remdev='s): the source's dmcrypt didn't open UUID=bb-22 with it, nor would the restored one"
            )
        };
        let removable = |k: &str| {
            format!(
                "N /etc/conf.d/dmcrypt's target=data: its key /k is read from the removable device LABEL=K (remdev=), which the restore neither reads nor makes: the container is made with --key-file's key, which must be {k} that file on LABEL=K holds"
            )
        };
        let gone = |path: &str| {
            format!(
                "P /etc/conf.d/dmcrypt's target=data: its key file {path} wasn't there when the dump was made, so it isn't in the backup and the restored system couldn't open UUID=bb-22"
            )
        };
        let gpg = "N /etc/conf.d/dmcrypt's target=data: its key file /k is gpg-encrypted; the container is made with --key-file's key, which must be the decrypted key, and the restored file stays as it was";
        let (gone_k, gone_f) = (&*gone("/k"), &*gone("/f"));
        let gone_swap = &*gone_k.replace("target=", "swap=");
        each_says(&[
            // No key=.
            ("", "key_file; key_mode 'x'; key_present false", &[]),
            ("", "key_file 7; remdev 'LABEL=K'", &[]),
            (
                "",
                "key_file '/k:remdev'; key_path '/k'; key_mode 'remdev'; remdev 'LABEL=K'; key_present false",
                &[&bad("/k:remdev", "\"remdev\"")],
            ),
            ("", "key_file '/k'; key_mode ''", &[&bad("/k", "\"\"")]),
            (
                "",
                "key_file '/k'; key_mode 'GPG'",
                &[&bad("/k", "\"GPG\"")],
            ),
            (
                "",
                "key_file '/k'; key_mode 'r\\\\é'",
                &[&bad("/k", "\"r\\\\é\"")],
            ),
            // On a removable device no file is missed.
            (
                "",
                "key_file '/k:LABEL=K'; key_path '/k'; remdev 'LABEL=K'; key_present false",
                &[&removable("the key")],
            ),
            (
                "backup_sources []",
                "key_path '/k'; key_mode 'gpg'; remdev 'LABEL=K'",
                &[&removable("the decrypted key")],
            ),
            (
                "",
                "key_file '/k:gpg'; key_path '/k'; key_mode 'gpg'; remdev 7",
                &[gpg],
            ),
            (
                "",
                "key_path '/k'; key_mode 'gpg'; key_present false",
                &[gone_k, gpg],
            ),
            // `reg` where no mode is given, and key_file where no path is.
            (
                "",
                "key_file '/f'; key_path '/k'; key_mode; key_present false",
                &[gone_k],
            ),
            ("", "key_file '/f'; key_mode 7", &[]),
            (
                "",
                "key_file '/f'; key_path null; key_present false",
                &[gone_f],
            ),
            // A swap's key file is missed as a target's is.
            (
                "",
                "type 'swap'; key_path '/k'; key_present false",
                &[gone_swap],
            ),
        ]);
    }

    /// Its key file is asked for only where the restore would bring it back.
    #[test]
    fn keys_the_restore_does_not_bring_back() {
        // autorewritten
        for key in [
            "/dev/urandom",
            "/run/k",
            "/proc/k",
            "/sys/k",
            "none",
            "/etc/../k",
            "/k:LABEL=K",
        ] {
            let edits = format!("key_path '{key}'; key_present false");
            each_says(&[("backup_sources []", &edits, &[])]);
        }
    }

    #[test]
    fn key_files_in_the_backup() {
        // autorewritten
        let missed = "P /etc/conf.d/dmcrypt's target=data: its key file /etc/keys/data.key is on a mount that isn't in the backup, so the restored system couldn't open UUID=bb-22";
        let gone = "P /etc/conf.d/dmcrypt's target=data: its key file /etc/keys/data.key wasn't there when the dump was made, so it isn't in the backup and the restored system couldn't open UUID=bb-22";
        let list = |key: &str, all: &str| {
            let each = all.split_whitespace();
            let each: Vec<String> = each.map(|x| format!("{{'{key}': {x}}}")).collect();
            format!("[{}]", each.join(", "))
        };
        for (mounts, sources, is_in) in [
            ("'/'", "'/'", true),
            ("'/'", "'/home' '/'", true),
            ("'/'", "", false),
            // The longest mount point above it counts, in either order.
            ("'/' '/etc'", "'/'", false),
            ("'/etc' '/'", "'/'", false),
            ("'/etc/keys' '/etc' '/'", "'/' '/etc'", false),
            ("'/' '/etc'", "'/etc'", true),
            ("'/' '/etc/keys/data.key'", "'/'", false),
            ("'/' '/etc/key' '/etc/keys/data.key/x'", "'/'", true),
            // A source inside that mount isn't the mount.
            ("'/'", "'/etc'", false),
            ("'/' 7", "7 '/'", true),
            // No mount above it: any source above it.
            ("", "'/'", true),
            ("'/boot'", "'/home' '/etc'", true),
            ("", "'/etc/keys/data.key'", true),
            ("", "'/et' '/etc/keys/data.key/x'", false),
            ("", "7", false),
        ] {
            let storage = format!(
                "mounts {}; backup_sources {}",
                list("target", mounts),
                list("path", sources)
            );
            let want: &[&str] = if is_in { &[] } else { &[missed] };
            each_says(&[(&storage, "", want)]);
        }
        // Only `false` says that the file was gone; then its mount is no
        // matter.
        for present in ["key_present null", "key_present", "key_present 'false'"] {
            each_says(&[
                ("", present, &[]),
                ("backup_sources []", present, &[missed]),
            ]);
        }
        each_says(&[
            ("", "key_present false", &[gone]),
            ("backup_sources []", "key_present false", &[gone]),
        ]);
        each_says(&[("mounts null; backup_sources null", "", &[missed])]);
        // It is the path in key= that is looked for, not key_file's text.
        let storage = "mounts [{'target': '/'}, {'target': '/k'}]";
        let missed = missed.replace("/etc/keys/data.key", "/k");
        each_says(&[(
            storage,
            "key_file '/etc/keys/data.key'; key_path '/k'",
            &[&missed],
        )]);
    }
}
