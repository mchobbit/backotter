//! What setup offers and says from the dump: the keyboards (Setup step 6), the
//! LUKS volumes' keyslots (step 8, decision 11), and the notes on an encrypted
//! backup drive.  Pure, over the layout.

use crate::config::Keyboard;
use bko_holt::json::Value;
use std::collections::BTreeSet;

/// One keyboard offered, with where the dump found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardOffer {
    pub keyboard: Keyboard,
    pub from: String,
}

/// K as a person reads it: `de (nodeadkeys)`, `us`, `over SSH`.
pub fn keyboard_shown(k: &Keyboard) -> String {
    match k {
        Keyboard::Ssh => "over SSH".into(),
        Keyboard::Xkb { layout, variant } if variant.is_empty() => layout.clone(),
        Keyboard::Xkb { layout, variant } => format!("{layout} ({variant})"),
    }
}

/// The keyboard V names, or None unless both names keep to the dump's
/// `xkb_name` rules (lower case, digits, '_', '-'; at most 32 bytes).  Only
/// the variant may be missing or empty.
fn xkb_of(v: &Value) -> Option<Keyboard> {
    // autorewritten
    let well_formed = |s: &str| {
        s.len() <= 32
            && s.bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    };
    let layout = v.get_str("layout")?;
    let variant = v.get_str("variant").unwrap_or("");
    (!layout.is_empty() && well_formed(layout) && well_formed(variant)).then(|| Keyboard::Xkb {
        layout: layout.to_string(),
        variant: variant.to_string(),
    })
}

/// The keyboards of LAYOUT, the dump, in XKB names, each once, under the
/// first place that has it: the machine's own (`keyboard.canonical`, which
/// is the console's keymap turned into XKB's names by the dump's
/// kbd-model-map rows when no XKB layout is set), the X11 default, the
/// start-up prompt's (`boot_prompt`) and each container's (`prompts`), then
/// the users' desktop layouts (`--keyboard-desktop`).  "Over SSH" is always
/// offered beside them by the asker.
pub fn keyboards(layout: &Value) -> Vec<KeyboardOffer> {
    // autorewritten
    let own = match layout.str_at(&["keyboard", "canonical", "from"]) {
        Some("console") => "the console's keymap",
        _ => "the system's keyboard",
    };
    let machine = [
        (own, layout.at(&["keyboard", "canonical"])),
        ("the X11 default", layout.at(&["keyboard", "xkb"])),
        (
            "the start-up passphrase prompt",
            layout.at(&["keyboard", "boot_prompt", "xkb"]),
        ),
    ];
    let prompts = layout
        .arr_at(&["keyboard", "prompts"])
        .iter()
        .map(|p| ("a start-up passphrase prompt", p.get("xkb")));
    let desktops = layout
        .arr_at(&["keyboard", "desktop"])
        .iter()
        .flat_map(|d| d.arr_at(&["layouts"]))
        .map(|l| ("a user's desktop", Some(l)));

    let mut offers: Vec<KeyboardOffer> = Vec::new();
    for (from, named) in machine.into_iter().chain(prompts).chain(desktops) {
        let Some(keyboard) = named.and_then(xkb_of) else {
            continue;
        };
        if offers.iter().all(|o| o.keyboard != keyboard) {
            offers.push(KeyboardOffer {
                keyboard,
                from: from.to_string(),
            });
        }
    }
    offers
}

/// One LUKS volume as setup lists it (Setup step 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Luks {
    pub name: String,
    pub version: String,
    pub uuid: String,
    /// Keyslots a passphrase or recovery key opens.
    pub usable: Vec<String>,
    /// Keyslots a machine token holds, each with its token's type.
    pub machine: Vec<(String, String)>,
}

/// Every LUKS volume of LAYOUT with its keyslots, as decision 11 judges them
/// (`luks2_keyslots`): each disk's, then its partitions', then those on
/// arrays, mappings, loop and other devices.
pub fn luks(layout: &Value) -> Vec<Luks> {
    let devices = |kind: &str| layout.arr_at(&["storage", kind]);
    let on_disks = devices("disks")
        .iter()
        .flat_map(|disk| std::iter::once(disk).chain(disk.arr_at(&["partitions"])));
    let on_others = ["md_arrays", "dm_devices", "loop_devices", "other_devices"]
        .into_iter()
        .flat_map(devices);
    on_disks.chain(on_others).filter_map(luks_on).collect()
}

/// The LUKS volume on DEVICE, if that is what it holds.  What the dump
/// doesn't say of it is `?`.
fn luks_on(device: &Value) -> Option<Luks> {
    // autorewritten
    let content = device.get("content")?;
    if content.get_str("type") != Some("crypto_LUKS") {
        return None;
    }
    let text = |v: &Value, key: &str| v.get_str(key).unwrap_or("?").to_string();
    let version = text(content, "version");
    let (usable, machine) = if version == "1" {
        // LUKS1 has no tokens, and the dump only counts its keyslots.  A
        // volume of unknown version is read as LUKS2's.
        let n = content.get_u64("keyslots_active").unwrap_or(0);
        let counted = (0..n).map(|i| format!("{i} of {n} active")).collect();
        (counted, Vec::new())
    } else {
        luks2_keyslots(content)
    };
    Some(Luks {
        name: text(device, "name"),
        version,
        uuid: text(content, "uuid"),
        usable,
        machine,
    })
}

/// The keyslots of a LUKS2 volume's CONTENT, as `Luks` has them (`usable`,
/// `machine`) and as decision 11 judges them (run/decide.rs `token_only`):
/// one that a `systemd-tpm2`, `systemd-fido2`, `systemd-pkcs11` or clevis
/// token holds isn't usable; any other is, a `systemd-recovery` one too.
fn luks2_keyslots(content: &Value) -> (Vec<String>, Vec<(String, String)>) {
    // autorewritten
    // A keyslot's number is text in LUKS2's own JSON; a plain number will do.
    let slot_id = |v: &Value| {
        v.as_str()
            .map(str::to_string)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    };
    let mut held: Vec<(String, &str)> = Vec::new();
    for token in content.arr_at(&["tokens"]) {
        let kind = token.get_str("type");
        if let Some(kind) = kind.filter(|k| bko_holt::source::parse::MACHINE_TOKENS.contains(k)) {
            let slots = token.arr_at(&["keyslots"]).iter().filter_map(slot_id);
            held.extend(slots.map(|slot| (slot, kind)));
        }
    }

    let mut usable = Vec::new();
    let mut machine = Vec::new();
    for keyslot in content.arr_at(&["keyslots"]) {
        let Some(slot) = keyslot.get("id").and_then(slot_id) else {
            continue;
        };
        // Held by two tokens, it is listed with the first.
        match held.iter().find(|(s, _)| *s == slot) {
            Some((_, kind)) => machine.push((slot, (*kind).to_string())),
            None => usable.push(slot),
        }
    }
    (usable, machine)
}

/// Setup's lines for VOLS: each volume's usable keyslots, and what a
/// restore asks for.
pub fn luks_lines(vols: &[Luks]) -> Vec<String> {
    let mut lines: Vec<String> = vols.iter().map(luks_line).collect();
    if !vols.is_empty() {
        lines.push(
            "A restore opens each volume's kept header with the passphrase it had when that backup was made: change a LUKS passphrase later, and a restore of an older backup asks for the old one".to_string(),
        );
    }
    lines
}

/// VOL and what opens it, on one line.
fn luks_line(vol: &Luks) -> String {
    // autorewritten
    let usable = if vol.version == "1" {
        format!("{} active keyslot(s)", vol.usable.len())
    } else if vol.usable.is_empty() {
        "no keyslot a passphrase or recovery key opens".to_string()
    } else {
        format!(
            "keyslot(s) {} open with a passphrase or recovery key",
            vol.usable.join(", ")
        )
    };
    let held: Vec<String> = vol
        .machine
        .iter()
        .map(|(slot, kind)| format!("{slot} ({kind})"))
        .collect();
    let machine = if held.is_empty() {
        String::new()
    } else {
        format!("; held by machine tokens: {}", held.join(", "))
    };
    format!(
        "LUKS{} volume {} (UUID {}): {usable}{machine}",
        vol.version, vol.name, vol.uuid
    )
}

/// Setup's notes for a backup drive in the LUKS container UUID, as FULL, the
/// dump of every disk, describes it: what a restore needs to open it on the
/// rescue stick, which has no key file, TPM or security key of this
/// machine's.
pub fn drive_luks_lines(full: &Value, uuid: &str) -> Vec<String> {
    // autorewritten
    let vol = luks(full)
        .into_iter()
        .find(|v| v.uuid.eq_ignore_ascii_case(uuid));
    let at = match &vol {
        Some(v) => format!("/dev/{}", v.name),
        None => format!("UUID {uuid}"),
    };
    if let Some(held) = vol.as_ref().and_then(only_machine_keys) {
        return vec![format!(
            "the backup drive is encrypted (LUKS, {at}) and no passphrase opens it, only keys the rescue stick can't use ({held}): the stick couldn't open it, so a restore would be impossible: add a passphrase or recovery key (`systemd-cryptenroll --recovery-key`) and keep it"
        )];
    }
    let mut lines = vec![format!(
        "the backup drive is encrypted (LUKS, {at}): a restore needs its passphrase or recovery key, typed on the rescue stick; a key file or this machine's TPM can't open it there"
    )];
    // Whether the key file is all that opens it can't be told.
    if let Some(file) = key_file(full, uuid, vol.as_ref()) {
        lines.push(format!(
            "this machine opens the backup drive with the key file {file}, which the rescue stick doesn't have: be sure you know a passphrase for it too, or add one (`cryptsetup luksAddKey`)"
        ));
    }
    lines
}

/// The types of the tokens that hold VOL's keyslots, each once and sorted, if
/// they hold every one.  None too if no keyslot is known: then it can't be
/// told.
fn only_machine_keys(vol: &Luks) -> Option<String> {
    if !vol.usable.is_empty() || vol.machine.is_empty() {
        return None;
    }
    let kinds: BTreeSet<&str> = vol.machine.iter().map(|(_, kind)| kind.as_str()).collect();
    Some(kinds.into_iter().collect::<Vec<_>>().join(", "))
}

/// The key file that FULL's crypttab (or `OpenRC`'s dmcrypt, whose entries
/// are alike) has for the LUKS container UUID: the first in an entry that
/// names it by that UUID, or that resolves to VOL, its volume.
fn key_file<'a>(full: &'a Value, uuid: &str, vol: Option<&Luks>) -> Option<&'a str> {
    // autorewritten
    let by_uuid = format!("UUID={uuid}");
    let is_for_it = |entry: &Value| {
        let device = entry.get_str("device");
        device.is_some_and(|d| d.eq_ignore_ascii_case(&by_uuid))
            || vol.is_some_and(|v| entry.get_str("resolves_to") == Some(v.name.as_str()))
    };
    full.arr_at(&["storage", "crypttab"])
        .iter()
        .chain(full.arr_at(&["storage", "dmcrypt", "entries"]))
        .filter(|entry| is_for_it(entry))
        .find_map(|entry| entry.get_str("key_file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_offers() {
        let l = bko_holt::json::parse(
            r#"{"keyboard": {
                "canonical": {"layout": "de", "variant": "nodeadkeys", "from": "console"},
                "xkb": {"source": "/etc/default/keyboard", "model": "pc105", "layout": "de", "variant": "nodeadkeys", "options": null},
                "boot_prompt": {"where": "initramfs", "xkb": {"layout": "us", "variant": null}},
                "prompts": [{"kind": "luks", "xkb": {"layout": "us", "variant": null}}],
                "desktop": [{"source": "kde", "layouts": [{"layout": "fr", "variant": "bepo"}, {"layout": "de latin1", "variant": null}]}],
                "at_setup": null}}"#,
        )
        .unwrap();
        let k = keyboards(&l);
        let shown: Vec<String> = k.iter().map(|o| keyboard_shown(&o.keyboard)).collect();
        // Each once, XKB names only (the bad desktop name dropped).
        assert_eq!(shown, ["de (nodeadkeys)", "us", "fr (bepo)"]);
        assert_eq!(k[0].from, "the console's keymap");
        assert_eq!(k[1].from, "the start-up passphrase prompt");
        assert!(keyboards(&bko_holt::json::parse(r#"{"keyboard": null}"#).unwrap()).is_empty());
        assert_eq!(keyboard_shown(&Keyboard::Ssh), "over SSH");
    }

    #[test]
    fn luks_listing() {
        let l = bko_holt::json::parse(
            r#"{"storage": {"disks": [{"name": "nvme0n1", "partitions": [
                {"name": "nvme0n1p3", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "u3",
                  "keyslots": [{"id": "0"}, {"id": 1}, {"id": "2"}],
                  "tokens": [{"type": "systemd-tpm2", "keyslots": ["1"]}, {"type": "systemd-recovery", "keyslots": ["2"]}]}},
                {"name": "nvme0n1p4", "content": {"type": "crypto_LUKS", "version": "1", "uuid": "u4", "keyslots_active": 2}},
                {"name": "nvme0n1p5", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "u5",
                  "keyslots": [{"id": "0"}], "tokens": [{"type": "systemd-fido2", "keyslots": ["0"]}]}}]}]}}"#,
        )
        .unwrap();
        let v = luks(&l);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].usable, ["0", "2"]);
        assert_eq!(
            v[0].machine,
            [("1".to_string(), "systemd-tpm2".to_string())]
        );
        assert!(v[2].usable.is_empty());
        let lines = luks_lines(&v);
        assert!(lines[0].contains("keyslot(s) 0, 2 open"), "{lines:?}");
        assert!(lines[0].contains("1 (systemd-tpm2)"), "{lines:?}");
        assert!(lines[1].contains("2 active keyslot(s)"), "{lines:?}");
        assert!(lines[2].contains("no keyslot a passphrase"), "{lines:?}");
        assert!(lines[3].contains("when that backup was made"));
        // Decision 11 refuses the third, as the run does.
        assert_eq!(crate::run::decide::token_only(&l).len(), 1);
        assert!(luks_lines(&[]).is_empty());
    }

    #[test]
    fn an_encrypted_backup_drive() {
        // The container on sdb1, as the dump describes it; the crypttab.
        let said = |content: &str, crypttab: &str| {
            let full = bko_holt::json::parse(&format!(
                r#"{{"storage": {{"crypttab": [{crypttab}], "disks": [{{"name": "sdb", "partitions": [
                    {{"name": "sdb1", "content": {{"type": "crypto_LUKS", "uuid": "5a5a-0005", {content}}}}}]}}]}}}}"#
            ))
            .unwrap();
            drive_luks_lines(&full, "5A5A-0005")
        };
        let v2 = |slots: &str, tokens: &str| {
            format!(r#""version": "2", "keyslots": [{slots}], "tokens": [{tokens}]"#)
        };
        let tpm = r#"{"type": "systemd-tpm2", "keyslots": ["1"]}"#;
        // A passphrase opens it, whatever else does: it is what a restore
        // needs.
        let needs = "the backup drive is encrypted (LUKS, /dev/sdb1): a restore needs its passphrase or recovery key, typed on the rescue stick; a key file or this machine's TPM can't open it there";
        for content in [
            v2(r#"{"id": "0"}"#, ""),
            v2(r#"{"id": "0"}, {"id": "1"}"#, tpm),
            v2(
                r#"{"id": "1"}, {"id": "2"}"#,
                &format!(r#"{tpm}, {{"type": "systemd-recovery", "keyslots": ["2"]}}"#),
            ),
            r#""version": "1", "keyslots_active": 1"#.to_string(),
            // Its header not read: never said to have no passphrase.
            r#""version": "2""#.to_string(),
        ] {
            assert_eq!(said(&content, ""), [needs], "{content}");
        }
        // Only a TPM or its like does: the stick couldn't open it.
        for (content, held) in [
            (v2(r#"{"id": 1}"#, tpm), "systemd-tpm2"),
            (
                v2(
                    r#"{"id": "0"}, {"id": "1"}"#,
                    &format!(r#"{tpm}, {{"type": "clevis", "keyslots": ["0"]}}"#),
                ),
                "clevis, systemd-tpm2",
            ),
        ] {
            assert_eq!(
                said(&content, ""),
                [format!(
                    "the backup drive is encrypted (LUKS, /dev/sdb1) and no passphrase opens it, only keys the rescue stick can't use ({held}): the stick couldn't open it, so a restore would be impossible: add a passphrase or recovery key (`systemd-cryptenroll --recovery-key`) and keep it"
                )],
                "{content}"
            );
        }
        // crypttab opens it with a key file (its row by UUID, or by what it
        // resolves to): said too.  A row without one, or another volume's:
        // nothing more.
        let one = v2(r#"{"id": "0"}"#, "");
        for row in [
            r#"{"name": "bk", "device": "UUID=5A5A-0005", "key_file": "/etc/bk.key"}"#,
            r#"{"name": "x", "device": "LABEL=y", "key_file": null, "resolves_to": "vda3"},
               {"name": "bk", "device": "PARTLABEL=bk", "key_file": "/etc/bk.key", "resolves_to": "sdb1"}"#,
        ] {
            assert_eq!(
                said(&one, row),
                [
                    needs,
                    "this machine opens the backup drive with the key file /etc/bk.key, which the rescue stick doesn't have: be sure you know a passphrase for it too, or add one (`cryptsetup luksAddKey`)"
                ],
                "{row}"
            );
        }
        for row in [
            r#"{"name": "bk", "device": "UUID=5a5a-0005", "key_file": null}"#,
            r#"{"name": "root", "device": "UUID=u3", "key_file": "/r.key", "resolves_to": "vda3"}"#,
        ] {
            assert_eq!(said(&one, row), [needs], "{row}");
        }
        // A container the dump doesn't have: by its UUID.
        let none = bko_holt::json::parse("{}").unwrap();
        assert_eq!(
            drive_luks_lines(&none, "5a5a-0005"),
            [needs.replace("/dev/sdb1", "UUID 5a5a-0005")]
        );
    }
}
