//! transactional-update systems (openSUSE `MicroOS` and Aeon; SL Micro, Leap
//! Micro and Leap 16.1's immutable mode would match too): how to tell one,
//! and what the dump records of it (boot.transactional).
//! docs/design/aeon.md has the layout: a read-only btrfs root that changes
//! only through transactional-update, which writes each change into a new
//! snapper snapshot (`@/.snapshots/N/snapshot`, the btrfs `ro` property
//! set) and makes it the btrfs default; the next boot boots it, and
//! health-checker sets the default back after a failed first boot.  Each
//! slot has its own writable `/etc` subvolume nested in it (since
//! transactional-update 5.0; before, an overlay on /etc).
//!
//! It is one when fstab mounts `/` read-only (`ro`, or util-linux's
//! `ro=vfs`, `MicroOS`'s), the running root is a snapper slot whose subvolume
//! is read-only, and tukit or transactional-update is installed.  It
//! doesn't depend on os-release's ID.  load (load/transactional.rs) takes
//! from here the booted slot and the default (they differ while an update
//! is pending), health-checker's state (the subvolume ID it would roll back
//! to, by path), transactional-update's state and the loader's mode.

use crate::json::{Obj, Value};
use crate::sys::Sys;

/// transactional-update's own state: snapshot numbers, kept across runs.
pub(crate) const TU_STATE: &str = "/var/lib/misc/transactional-update.state";
/// health-checker's state on GRUB: the last good slot, by btrfs subvolume
/// ID (`LAST_WORKING_BTRFS_ID`, what its rollback sets as the default) and
/// by path (`LAST_WORKING_SNAPSHOT`).
pub(crate) const HC_STATE: &str = "/var/lib/misc/health-check.state";
/// health-checker's own test for the BLS path (systemd-boot with
/// sdbootutil's per-snapshot entries) over GRUB's.
pub(crate) const BLS_ENTRIES: &str = "/boot/efi/loader/entries";
pub(crate) const TOOLS: [&str; 2] = ["/usr/sbin/tukit", "/usr/sbin/transactional-update"];
/// fde-tools' and sdbootutil's settings on an encrypted system (Aeon): the
/// PCRs the TPM2 key is sealed to (`FDE_SEAL_PCR_LIST`), recorded as
/// `boot.transactional.fde_seal_pcr_list` when the file is there.
pub(crate) const FDE_TOOLS: &str = "/etc/sysconfig/fde-tools";

/// fstab's options make the mount read-only: `ro`, or `ro=vfs` / `ro=fs`.
pub(crate) fn ro_in_fstab(options: &str) -> bool {
    options
        .split(',')
        .any(|o| o == "ro" || o.starts_with("ro="))
}

/// KEY=VALUE lines of a shell-sourced state file, quotes taken off, in
/// order; anything else (comments, blank lines) left out.  A key may be an
/// array's element (`REBOOT_ASSOCS[2]`).
pub(crate) fn parse_state(text: &str) -> Vec<(String, String)> {
    fn in_key(b: u8) -> bool {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'[' | b']')
    }
    text.lines()
        .filter_map(|line| line.trim().split_once('='))
        .filter(|(key, _)| !key.is_empty() && key.bytes().all(in_key))
        .map(|(key, value)| (key.to_string(), crate::osrel::unquote(value)))
        .collect()
}

/// A subvolume path as the layout's other paths are: from the top level,
/// without `<FS_TREE>/` or slashes around it.
fn norm(p: &str) -> String {
    p.trim_start_matches("<FS_TREE>/")
        .trim_matches('/')
        .to_string()
}

/// A slot as boot.transactional records it: its path, ID and number.  The
/// default may be a subvolume that is no slot, which has no number.
fn slot(path: &str, id: Option<u64>) -> Value {
    let number = crate::load::shared::snapper_slot(path).map(|(_, n)| n);
    Obj::new()
        .set("path", path)
        .set("id", id)
        .set("snapshot", number)
        .build()
}

/// boot.transactional for this system, or None when it isn't one.  FSTAB
/// and BTRFS are the dump's storage.fstab and storage.btrfs.
pub(crate) fn read(sys: &Sys, fstab: &Value, btrfs: &Value) -> Option<Value> {
    // autorewritten
    let fstab = fstab.as_array()?;
    let root = fstab.iter().find(|e| e.get_str("file") == Some("/"))?;
    let root_options = root.get_str("options").unwrap_or("");
    if root.get_str("type") != Some("btrfs") || !ro_in_fstab(root_options) {
        return None;
    }
    let tools: Vec<&str> = TOOLS.into_iter().filter(|t| sys.is_file(t)).collect();
    if tools.is_empty() {
        return None;
    }
    let (fs, booted) = btrfs
        .as_array()?
        .iter()
        .find_map(|fs| Some((fs, mounted_at_root(fs)?)))?;
    crate::load::shared::snapper_slot(&booted)?;
    let booted_subvolume = subvolume(fs, &booted)?;
    // Null: it couldn't be read, and what's above says enough.
    if booted_subvolume.get_bool("readonly") == Some(false) {
        return None;
    }

    // It is one.  Only from here on may anything be warned of.
    let etc = kind_of_etc(fstab, fs, &booted);
    if etc == "overlay" {
        sys.warn_refused("transactional-update: /etc is an overlay (a system from before transactional-update 5.0): bko-holt load restores only systems whose /etc is a subvolume in each snapshot; `transactional-update migrate-etc` or a fresh install moves it", None);
    }
    let tu_state = sys.read(TU_STATE).map(|text| tu_state_json(&text));
    let hc_state = sys.read(HC_STATE).map(|text| hc_state_json(&text));
    let pcrs = sys
        .read(FDE_TOOLS)
        .and_then(|text| last_value(&parse_state(&text), "FDE_SEAL_PCR_LIST"));
    let loader_mode = if sys.is_dir(BLS_ENTRIES) {
        "bls"
    } else {
        "grub"
    };

    let default = fs.get("default_subvolume");
    let default_path = default.and_then(|d| d.get_str("path")).map(norm);
    let default_id = default.and_then(|d| d.get_u64("id"));
    let pending_update = match default {
        // It couldn't be read.
        Some(Value::Null) => None,
        _ => Some(default_path.as_ref().is_some_and(|path| *path != booted)),
    };

    let transactional = Obj::new()
        .set("filesystem", fs.get("uuid").cloned())
        .set("fstab_root_options", root_options)
        .set("tools", tools)
        .set("booted", slot(&booted, booted_subvolume.get_u64("id")))
        .set("default", default_path.map(|path| slot(&path, default_id)))
        .set("pending_update", pending_update)
        .set("etc", etc)
        .set("loader_mode", loader_mode)
        .set("transactional_update_state", tu_state)
        .set("health_check_state", hc_state)
        // Only when fde-tools' file is there (Aeon's LUKS2 with TPM2): any
        // other system's dump is as it was, without the key.
        .set_some("fde_seal_pcr_list", pcrs);
    Some(transactional.build())
}

/// The path of the subvolume that this btrfs has mounted at /, if it has one
/// there.
fn mounted_at_root(fs: &Value) -> Option<String> {
    let mounts = fs.get_arr("mounted_subvolumes")?;
    let root = mounts.iter().find(|m| m.get_str("target") == Some("/"))?;
    Some(crate::covered::bare(root.get_str("subvol")?))
}

/// What this btrfs lists of the subvolume at PATH.
fn subvolume<'a>(fs: &'a Value, path: &str) -> Option<&'a Value> {
    fs.get_arr("subvolumes")?
        .iter()
        .find(|s| s.get_str("path").is_some_and(|p| norm(p) == path))
}

/// What /etc is: a subvolume nested in the slot (transactional-update 5.0
/// and later), or the old overlay, which fstab mounts.
fn kind_of_etc(fstab: &[Value], fs: &Value, booted: &str) -> &'static str {
    // autorewritten
    let is_overlay =
        |e: &Value| e.get_str("file") == Some("/etc") && e.get_str("type") == Some("overlay");
    if fstab.iter().any(is_overlay) {
        "overlay"
    } else if subvolume(fs, &format!("{booted}/etc")).is_some() {
        "subvolume"
    } else {
        "directory"
    }
}

/// transactional-update's state: every key as the file has it.
fn tu_state_json(text: &str) -> Value {
    let mut state = Obj::new();
    for (key, value) in parse_state(text) {
        state.put(&key, value);
    }
    state.build()
}

/// health-checker's state: the slot it would roll back to.  The ID also as
/// the file has it, for one that is no number.
fn hc_state_json(text: &str) -> Value {
    // autorewritten
    let state = parse_state(text);
    let raw_id = last_value(&state, "LAST_WORKING_BTRFS_ID");
    let id = raw_id.as_ref().and_then(|id| id.parse::<u64>().ok());
    let snapshot = last_value(&state, "LAST_WORKING_SNAPSHOT").map(|path| norm(&path));
    Obj::new()
        .set("last_working_btrfs_id", id)
        .set("last_working_btrfs_id_raw", raw_id)
        .set("last_working_snapshot", snapshot)
        .build()
}

/// KEY's value as a shell that sources the file has it: the last one set.
fn last_value(state: &[(String, String)], key: &str) -> Option<String> {
    let (_, value) = state.iter().rfind(|(k, _)| k == key)?;
    Some(value.clone())
}

/// BOOT (the dump's boot section) with boot.transactional in it.
pub(crate) fn add_to_boot(mut boot: Value, t: Option<Value>) -> Value {
    if let (Value::Obj(keys), Some(t)) = (&mut boot, t) {
        keys.push(("transactional".into(), t));
    }
    boot
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// The microos guest's /etc/fstab (docs/design/aeon.md, "What M1
    /// found"), as the dump has it, and its storage.btrfs, trimmed.
    pub(crate) const FSTAB: &str = r#"[
 {"spec": "UUID=a534a4d5-21d8-64fa-7aa4-eb6434980056", "file": "/", "type": "btrfs", "options": "ro=vfs", "resolves_to": "vda3"},
 {"spec": "UUID=a534a4d5-21d8-64fa-7aa4-eb6434980056", "file": "/.snapshots", "type": "btrfs", "options": "defaults,subvol=@/.snapshots", "resolves_to": "vda3"},
 {"spec": "UUID=a534a4d5-21d8-64fa-7aa4-eb6434980056", "file": "/var", "type": "btrfs", "options": "defaults,subvol=@/var,x-initrd.mount", "resolves_to": "vda3"},
 {"spec": "UUID=16DB-949C", "file": "/boot/efi", "type": "vfat", "options": "defaults,umask=0077", "resolves_to": "vda2"},
 {"spec": "/etc", "file": "/etc", "type": "none", "options": "bind,x-initrd.mount", "resolves_to": null}
]"#;

    pub(crate) fn btrfs(default: (u64, &str)) -> String {
        // autorewritten
        format!(
            r#"[{{"uuid": "a534a4d5-21d8-64fa-7aa4-eb6434980056", "devices": ["vda3"],
 "mounted_subvolumes": [{{"target": "/", "subvol": "/@/.snapshots/2/snapshot"}}, {{"target": "/.snapshots", "subvol": "/@/.snapshots"}}, {{"target": "/etc", "subvol": "/@/.snapshots/2/snapshot/etc"}}, {{"target": "/var", "subvol": "/@/var"}}],
 "subvolumes": [
  {{"id": 256, "path": "<FS_TREE>/@", "readonly": false}},
  {{"id": 257, "path": "<FS_TREE>/@/.snapshots", "readonly": false}},
  {{"id": 258, "path": "<FS_TREE>/@/.snapshots/1/snapshot", "readonly": true}},
  {{"id": 263, "path": "<FS_TREE>/@/var", "readonly": false}},
  {{"id": 268, "path": "<FS_TREE>/@/.snapshots/1/snapshot/etc", "readonly": false}},
  {{"id": 269, "path": "<FS_TREE>/@/.snapshots/2/snapshot", "readonly": true}},
  {{"id": 270, "path": "@/.snapshots/2/snapshot/etc", "readonly": false}},
  {{"id": 271, "path": "<FS_TREE>/@/.snapshots/3/snapshot", "readonly": true}}
 ],
 "default_subvolume": {{"id": {}, "gen": 47, "top_level": 257, "path": "{}"}}}}]"#,
            default.0, default.1
        )
    }

    /// The guest's state files, as M1's check boot left them.
    pub(crate) const TU: &str = "LAST_WORKING_SNAPSHOTS=\"1 \"\nUNUSED_SNAPSHOTS=\"2 \"\nLAST_BOOTED=\"1\"\nREBOOT_ASSOCS[2]=reboot\nFORCE_REFRESH=\"0\"\n";
    pub(crate) const HC: &str =
        "LAST_WORKING_BTRFS_ID=269\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\n";

    /// Pieces of `FSTAB` and `guests_btrfs`, for `edited`.
    const ROOT_LINE: &str = r#""file": "/", "type": "btrfs", "options": "ro=vfs""#;
    const ETC_LINE: &str = r#""file": "/etc", "type": "none""#;
    const ETC_OVERLAY: &str = r#""file": "/etc", "type": "overlay""#;
    const ROOT_MOUNT: &str = r#"{"target": "/", "subvol": "/@/.snapshots/2/snapshot"}"#;
    const BOOTED: &str =
        r#"{"id": 269, "path": "<FS_TREE>/@/.snapshots/2/snapshot", "readonly": true}"#;
    const BOOTED_ETC: &str = r#""path": "@/.snapshots/2/snapshot/etc""#;
    const DEFAULT: &str =
        r#"{"id": 269, "gen": 47, "top_level": 257, "path": "@/.snapshots/2/snapshot"}"#;

    /// The guest's btrfs with no update pending.
    fn guests_btrfs() -> String {
        btrfs((269, "@/.snapshots/2/snapshot"))
    }

    /// TEXT with its one OLD made NEW.
    fn edited(text: &str, old: &str, new: &str) -> String {
        assert_eq!(text.matches(old).count(), 1, "{old}");
        text.replace(old, new)
    }

    /// The guest's files, by their real names: a wrong one in the constants
    /// shows.
    fn guest() -> Tree {
        let t = Tree::new("transactional");
        t.file("/usr/sbin/tukit", "")
            .file("/usr/sbin/transactional-update", "")
            .file("/var/lib/misc/transactional-update.state", TU)
            .file("/var/lib/misc/health-check.state", HC);
        t
    }

    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), true)
    }

    fn j(s: &str) -> Value {
        crate::json::parse(s).unwrap()
    }

    /// `read` of T, and what it warned of.
    fn read_warned(t: &Tree, fstab: &str, btrfs: &str) -> (Option<Value>, Vec<String>) {
        let s = sys(t);
        let record = read(&s, &j(fstab), &j(btrfs));
        (record, s.warnings())
    }

    /// The record of a system that is one and gives no warning.
    fn record(t: &Tree, fstab: &str, btrfs: &str) -> Value {
        let (record, warnings) = read_warned(t, fstab, btrfs);
        assert!(warnings.is_empty(), "{warnings:?}");
        record.expect("transactional")
    }

    /// The guest's record, whole: its keys and their order are the dump's.
    #[test]
    fn microos_is_transactional() {
        // autorewritten
        let t = guest();
        assert_eq!(
            record(&t, FSTAB, &guests_btrfs()),
            j(r#"{
 "filesystem": "a534a4d5-21d8-64fa-7aa4-eb6434980056",
 "fstab_root_options": "ro=vfs",
 "tools": ["/usr/sbin/tukit", "/usr/sbin/transactional-update"],
 "booted": {"path": "@/.snapshots/2/snapshot", "id": 269, "snapshot": 2},
 "default": {"path": "@/.snapshots/2/snapshot", "id": 269, "snapshot": 2},
 "pending_update": false,
 "etc": "subvolume",
 "loader_mode": "grub",
 "transactional_update_state": {"LAST_WORKING_SNAPSHOTS": "1 ", "UNUSED_SNAPSHOTS": "2 ",
  "LAST_BOOTED": "1", "REBOOT_ASSOCS[2]": "reboot", "FORCE_REFRESH": "0"},
 "health_check_state": {"last_working_btrfs_id": 269, "last_working_btrfs_id_raw": "269",
  "last_working_snapshot": "@/.snapshots/2/snapshot"}
}"#)
        );
        // A file isn't the ESP's directory of entries.
        t.file(BLS_ENTRIES, "");
        let v = record(&t, FSTAB, &guests_btrfs());
        assert_eq!(v.get_str("loader_mode"), Some("grub"));
    }

    /// The guest's own dump (load/transactional.rs's fixture, redacted):
    /// its storage gives back its boot.transactional, but for what the tree
    /// here has otherwise (the tools and transactional-update's state).
    #[test]
    fn the_guests_dump() {
        // autorewritten
        let dump = j(include_str!("../tests/fixtures/microos-fresh.json"));
        let storage = |key| dump.at(&["storage", key]).unwrap();
        let got = read(&sys(&guest()), storage("fstab"), storage("btrfs")).unwrap();
        let want = dump.at(&["boot", "transactional"]).unwrap();
        for k in [
            "filesystem",
            "fstab_root_options",
            "booted",
            "default",
            "pending_update",
            "etc",
            "loader_mode",
            "health_check_state",
        ] {
            assert!(want.get(k).is_some(), "{k}");
            assert_eq!(got.get(k), want.get(k), "{k}");
        }
        assert_eq!(
            want.str_at(&["booted", "path"]),
            Some("@/.snapshots/2/snapshot")
        );
    }

    /// Aeon's layout (the synthetic fixture: load/transactional.rs's
    /// `aeon()`, from the guest's disk read by vm-mount, until a real dump
    /// replaces it): its fstab (/ compress=zstd:1,ro=vfs on the LUKS2
    /// container's btrfs) and btrfs (slot 1 booted and the default) read as
    /// transactional, BLS (sdbootutil's entries on the ESP), no
    /// health-check.state (the BLS path writes none), fde-tools' PCRs.
    #[test]
    fn aeon_is_transactional() {
        // autorewritten
        let dump = j(include_str!("../tests/fixtures/aeon-synthetic.json"));
        let t = Tree::new("transactional-aeon");
        t.file("/usr/sbin/tukit", "")
            .file("/usr/sbin/transactional-update", "")
            .file(TU_STATE, "LAST_WORKING_SNAPSHOTS=\"1 \"\n")
            .file(
                "/boot/efi/loader/entries/aeon-7.3.3-1-default-1.conf",
                "title Aeon\n",
            )
            .file(
                "/etc/sysconfig/fde-tools",
                "# fde-tools\nFDE_SEAL_PCR_LIST=4,5,7,9\n",
            );
        let s = sys(&t);
        let storage = |key| dump.at(&["storage", key]).unwrap();
        let got = read(&s, storage("fstab"), storage("btrfs")).expect("transactional");
        let want = dump.at(&["boot", "transactional"]).unwrap();
        assert_eq!(&got, want, "{}", got.pretty());
        assert_eq!(got.get_str("loader_mode"), Some("bls"));
        assert_eq!(got.get_str("fde_seal_pcr_list"), Some("4,5,7,9"));
        assert_eq!(got.get("health_check_state"), Some(&Value::Null));
        assert_eq!(got.at(&["booted", "path"]), got.at(&["default", "path"]));
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// Tumbleweed, Leap and others: each lacks one thing, and hears nothing,
    /// not even of an overlay on /etc.
    #[test]
    fn what_isnt_transactional() {
        // autorewritten
        let t = guest();
        let with_overlay = edited(FSTAB, ETC_LINE, ETC_OVERLAY);
        let isnt = |t: &Tree, fstab: &str, btrfs: &str| {
            assert_eq!(read_warned(t, fstab, btrfs), (None, vec![]), "{fstab}");
        };
        for root in [
            r#""file": "/", "type": "btrfs", "options": "defaults""#,
            r#""file": "/", "type": "btrfs", "options": null"#,
            r#""file": "/", "type": "btrfs""#,
            r#""file": "/", "type": "ext4", "options": "ro""#,
            r#""file": "/", "options": "ro""#,
            r#""file": "/mnt", "type": "btrfs", "options": "ro""#,
            // The first of two counts.
            r#""file": "/", "type": "ext4", "options": "rw"}, {"file": "/", "type": "btrfs", "options": "ro""#,
        ] {
            isnt(&t, &edited(&with_overlay, ROOT_LINE, root), &guests_btrfs());
        }
        let writable = edited(BOOTED, "true", "false");
        let writable_first = format!("{writable}, {BOOTED}");
        for (old, new) in [
            // A snapper rollback's.
            (BOOTED, writable.as_str()),
            (BOOTED, &writable_first),
            // Not listed, or its path not read.
            (BOOTED, r#"{"id": 269, "path": null, "readonly": true}"#),
            // The top subvolume, writable and no snapper slot.
            (ROOT_MOUNT, r#"{"target": "/", "subvol": "/@"}"#),
            // No btrfs is known to be mounted at /.
            (ROOT_MOUNT, r#"{"target": "/", "subvol": null}"#),
            (
                ROOT_MOUNT,
                r#"{"target": "/mnt", "subvol": "/@/.snapshots/2/snapshot"}"#,
            ),
            (r#""mounted_subvolumes""#, r#""x""#),
            (r#""subvolumes""#, r#""x""#),
        ] {
            isnt(&t, &with_overlay, &edited(&guests_btrfs(), old, new));
        }
        // Read-only and listed, but not a snapper slot.
        let renamed = guests_btrfs().replace("/snapshot\"", "/snap\"");
        isnt(&t, &with_overlay, &renamed);
        isnt(&t, "null", &guests_btrfs());
        isnt(&t, &with_overlay, "null");
        // No transactional-update: a directory of the name isn't it.
        let bare = Tree::new("transactional-bare");
        bare.dir(TOOLS[0]);
        isnt(&bare, &with_overlay, &guests_btrfs());
    }

    /// tukit alone counts, and so does transactional-update.
    #[test]
    fn one_tool_is_enough() {
        for tool in TOOLS {
            let t = Tree::new("transactional-tool");
            t.file(tool, "");
            let v = record(&t, FSTAB, &guests_btrfs());
            assert_eq!(v.get("tools"), Some(&Value::from(vec![tool])));
        }
    }

    /// The booted slot's read-only flag that couldn't be read (null) doesn't
    /// make it another system.
    #[test]
    fn a_slot_whose_flag_wasnt_read_is_still_one() {
        let t = guest();
        for unread in [
            edited(BOOTED, "true", "null"),
            edited(BOOTED, r#", "readonly": true"#, ""),
        ] {
            let b = edited(&guests_btrfs(), BOOTED, &unread);
            assert_eq!(record(&t, FSTAB, &b), record(&t, FSTAB, &guests_btrfs()));
        }
    }

    /// The kernel escapes the space in the booted slot's path; `btrfs subvolume
    /// list` doesn't.
    #[test]
    fn a_slot_below_a_name_with_a_space() {
        // autorewritten
        let b = guests_btrfs()
            .replace(r#""/@/"#, r#""/a\\040b/"#)
            .replace("@/", "a b/");
        let v = record(&guest(), FSTAB, &b);
        assert_eq!(
            v.get("booted"),
            Some(&j(
                r#"{"path": "a b/.snapshots/2/snapshot", "id": 269, "snapshot": 2}"#
            ))
        );
        assert_eq!(v.get("etc"), Some(&Value::from("subvolume")));
    }

    /// Paths that only begin or end as the booted slot's aren't it.
    #[test]
    fn the_booted_slot_among_likes() {
        let t = guest();
        let likes = r#"{"id": 1, "path": "@/.snapshots/2/snapshot/x", "readonly": false},
  {"id": 2, "path": "x/@/.snapshots/2/snapshot", "readonly": false}, "#;
        let b = edited(&guests_btrfs(), BOOTED, &format!("{likes}{BOOTED}"));
        assert_eq!(record(&t, FSTAB, &b), record(&t, FSTAB, &guests_btrfs()));
    }

    /// Other btrfs before the root's: one that isn't mounted, one mounted
    /// elsewhere, and one at / whose subvolume wasn't read.
    #[test]
    fn the_btrfs_at_root_among_others() {
        let t = guest();
        let others = r#"[{"uuid": "a"},
 {"uuid": "b", "mounted_subvolumes": [{"target": "/srv", "subvol": "/@/.snapshots/2/snapshot"}]},
 {"uuid": "c", "mounted_subvolumes": [{"target": "/", "subvol": null}]}, "#;
        let b = guests_btrfs().replacen('[', others, 1);
        assert_eq!(record(&t, FSTAB, &b), record(&t, FSTAB, &guests_btrfs()));
    }

    /// The default differs from the booted slot while an update is pending;
    /// null is one that couldn't be read.
    #[test]
    fn default_and_pending_update() {
        // autorewritten
        let t = guest();
        let slot_3 = r#"{"path": "@/.snapshots/3/snapshot", "id": 271, "snapshot": 3}"#;
        let booted = r#"{"path": "@/.snapshots/2/snapshot", "id": null, "snapshot": 2}"#;
        for (dumped, default, pending) in [
            (
                r#"{"id": 271, "path": "@/.snapshots/3/snapshot"}"#,
                slot_3,
                "true",
            ),
            (
                r#"{"id": 271, "path": "<FS_TREE>/@/.snapshots/3/snapshot"}"#,
                slot_3,
                "true",
            ),
            // The paths say it, not the IDs.
            (r#"{"path": "@/.snapshots/2/snapshot"}"#, booted, "false"),
            // A default that is no slot.
            (
                r#"{"id": 256, "path": "@"}"#,
                r#"{"path": "@", "id": 256, "snapshot": null}"#,
                "true",
            ),
            (r#"{"id": 5}"#, "null", "false"),
            // A line of `btrfs subvolume get-default` that wasn't understood.
            (r#""ID 5 (FS_TREE)""#, "null", "false"),
            ("null", "null", "null"),
        ] {
            let v = record(&t, FSTAB, &edited(&guests_btrfs(), DEFAULT, dumped));
            assert_eq!(v.get("default"), Some(&j(default)), "{dumped}");
            assert_eq!(v.get("pending_update"), Some(&j(pending)), "{dumped}");
            assert_eq!(v.u64_at(&["booted", "id"]), Some(269), "{dumped}");
        }
        let b = edited(&guests_btrfs(), r#""default_subvolume""#, r#""x""#);
        let v = record(&t, FSTAB, &b);
        assert_eq!(v.get("default"), Some(&Value::Null));
        assert_eq!(v.get("pending_update"), Some(&Value::Bool(false)));
    }

    /// load refuses an overlay on /etc, so the dump says it; the overlay hides
    /// the slot's own /etc.
    #[test]
    fn etc_overlay_warns() {
        // autorewritten
        let t = guest();
        let s = sys(&t);
        let f = edited(FSTAB, ETC_LINE, ETC_OVERLAY);
        let v = read(&s, &j(&f), &j(&guests_btrfs())).unwrap();
        assert_eq!(v.get_str("etc"), Some("overlay"));
        let text = "transactional-update: /etc is an overlay (a system from before transactional-update 5.0): bko-holt load restores only systems whose /etc is a subvolume in each snapshot; `transactional-update migrate-etc` or a fresh install moves it";
        assert_eq!(s.warnings(), [text]);
        let refused = Obj::new()
            .set("text", text)
            .set("accept", Value::Null)
            .build();
        assert_eq!(s.restore_refused(), Some(vec![refused]));
    }

    /// Slot 1's nested /etc says nothing of the booted slot's.
    #[test]
    fn etc_without_its_subvolume_is_a_directory() {
        let b = edited(&guests_btrfs(), BOOTED_ETC, r#""path": null"#);
        let v = record(&guest(), FSTAB, &b);
        assert_eq!(v.get_str("etc"), Some("directory"));
    }

    /// What is too big to read is warned of, in the order it's looked at.
    #[test]
    fn warnings_in_order() {
        // autorewritten
        let t = guest();
        for path in [TU_STATE, HC_STATE, FDE_TOOLS] {
            let f = std::fs::File::create(t.file(path, "").p(path)).unwrap();
            f.set_len(crate::sys::READ_MAX + 1).unwrap();
        }
        let f = edited(FSTAB, ETC_LINE, ETC_OVERLAY);
        let (_, warnings) = read_warned(&t, &f, &guests_btrfs());
        let starts = ["transactional-update: ", TU_STATE, HC_STATE, FDE_TOOLS];
        assert_eq!(warnings.len(), starts.len(), "{warnings:?}");
        for (warning, start) in warnings.iter().zip(starts) {
            assert!(warning.starts_with(start), "{warnings:?}");
        }
    }

    /// The state files' three keys, as compact JSON; "" for one that isn't
    /// there.
    fn states(t: &Tree) -> [String; 3] {
        let v = record(t, FSTAB, &guests_btrfs());
        [
            "transactional_update_state",
            "health_check_state",
            "fde_seal_pcr_list",
        ]
        .map(|key| v.get(key).map(Value::compact).unwrap_or_default())
    }

    #[test]
    fn state_files_missing_empty_or_with_a_key_twice() {
        // autorewritten
        let t = Tree::new("transactional-state");
        t.file(TOOLS[0], "");
        assert_eq!(states(&t), ["null", "null", ""]);

        for path in [TU_STATE, HC_STATE, FDE_TOOLS] {
            t.file(path, "# nothing set\n");
        }
        let unset = r#"{"last_working_btrfs_id":null,"last_working_btrfs_id_raw":null,"last_working_snapshot":null}"#;
        assert_eq!(states(&t), ["{}", unset, ""]);

        // The last value of a key counts, as in the shell; it stays where
        // the key was first.
        t.file(TU_STATE, "A=1\nB=2\nA=3\n")
            .file(
                HC_STATE,
                "LAST_WORKING_SNAPSHOT=x\nLAST_WORKING_BTRFS_ID=1\nLAST_WORKING_BTRFS_ID=2\nLAST_WORKING_SNAPSHOT=/@/y/\n",
            )
            .file(FDE_TOOLS, "FDE_SEAL_PCR_LIST=7\nFDE_SEAL_PCR_LIST=\n");
        assert_eq!(
            states(&t),
            [
                r#"{"A":"3","B":"2"}"#,
                r#"{"last_working_btrfs_id":2,"last_working_btrfs_id_raw":"2","last_working_snapshot":"@/y"}"#,
                r#""""#
            ]
        );
    }

    /// health-checker's ID as a number, or null; its text is kept as it is.
    #[test]
    fn a_last_working_id_that_is_no_number() {
        // autorewritten
        let t = guest();
        for (raw, id) in [
            ("0269", Value::from(269u64)),
            ("269 ", Value::Null),
            ("-1", Value::Null),
            ("18446744073709551616", Value::Null),
            ("", Value::Null),
        ] {
            t.file(HC_STATE, format!("LAST_WORKING_BTRFS_ID=\"{raw}\"\n"));
            let v = record(&t, FSTAB, &guests_btrfs());
            let state = v.get("health_check_state").unwrap();
            assert_eq!(state.get("last_working_btrfs_id"), Some(&id), "{raw}");
            assert_eq!(state.get_str("last_working_btrfs_id_raw"), Some(raw));
        }
    }

    #[test]
    fn read_only_options() {
        // autorewritten
        for o in ["ro", "ro=vfs", "ro=", "defaults,ro", "ro,rw"] {
            assert!(ro_in_fstab(o), "{o}");
        }
        for o in [
            "",
            "defaults",
            "rw,subvol=@/x",
            "errors=remount-ro",
            "rofoo",
            "RO",
            "defaults, ro",
        ] {
            assert!(!ro_in_fstab(o), "{o}");
        }
    }

    #[test]
    fn state_lines() {
        // autorewritten
        for (line, key, value) in [
            ("A=\"1 2\"", "A", "1 2"),
            ("B=3\r", "B", "3"),
            ("  C[2]=r ", "C[2]", "r"),
            ("9_x='a b'", "9_x", "a b"),
            ("D=a=b", "D", "a=b"),
            ("E=", "E", ""),
            // Not one quoted word: as it is.
            ("F= \"x\"", "F", " \"x\""),
            ("G=\"x\" # y", "G", "\"x\" # y"),
        ] {
            assert_eq!(parse_state(line), [(key.into(), value.into())], "{line}");
        }
        for line in ["", "# x", "#A=1", "=x", "A", "export A=1", "A =1", "a-b=1"] {
            assert_eq!(parse_state(line), [], "{line}");
        }
        // In order, a key set twice there twice.
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        assert_eq!(
            parse_state("B=1\n\n# x\nA=2\r\nB=3"),
            [pair("B", "1"), pair("A", "2"), pair("B", "3")]
        );
    }

    #[test]
    fn subvolume_paths() {
        // autorewritten
        for (path, normal) in [
            ("@/x", "@/x"),
            ("/@/x/", "@/x"),
            ("<FS_TREE>/@", "@"),
            ("<FS_TREE>/<FS_TREE>//@//", "@"),
            ("<FS_TREE>", "<FS_TREE>"),
            ("/<FS_TREE>/@", "<FS_TREE>/@"),
        ] {
            assert_eq!(norm(path), normal, "{path}");
        }
    }

    /// The key comes last, and a dump that isn't one leaves BOOT as it was.
    #[test]
    fn boot_gets_the_key() {
        // autorewritten
        let boot = j(r#"{"loader": 1}"#);
        assert_eq!(add_to_boot(boot.clone(), None), boot);
        assert_eq!(
            add_to_boot(boot, Some(Value::Bool(true))),
            j(r#"{"loader": 1, "transactional": true}"#)
        );
        assert_eq!(
            add_to_boot(Value::Null, Some(Value::Bool(true))),
            Value::Null
        );
        // A key that is there already is never overwritten.
        let twice = add_to_boot(j(r#"{"transactional": 1, "x": 2}"#), Some(Value::Null));
        assert_eq!(
            twice.compact(),
            r#"{"transactional":1,"x":2,"transactional":null}"#
        );
    }
}
