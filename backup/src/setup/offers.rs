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
    /// Keyslots a passphrase or recovery key opens.  LUKS1's: one text for
    /// each active one, or `?` alone when the count can't be true.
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

/// How many keyslots a LUKS1 header has, active or not.
const LUKS1_KEYSLOTS: u64 = 8;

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
        let counted = if n <= LUKS1_KEYSLOTS {
            (0..n).map(|i| format!("{i} of {n} active")).collect()
        } else {
            vec!["?".to_string()]
        };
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
    let usable = if vol.version == "1" && vol.usable == ["?"] {
        "? active keyslot(s)".to_string()
    } else if vol.version == "1" {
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

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
    }

    // ---- the keyboards

    fn xkb(layout: &str, variant: &str) -> Keyboard {
        Keyboard::Xkb {
            layout: layout.into(),
            variant: variant.into(),
        }
    }

    /// What is offered from a dump whose `keyboard` is KEYBOARD, as setup
    /// lists it.
    fn offered(keyboard: &str) -> Vec<String> {
        keyboards(&json(&format!(r#"{{"keyboard": {keyboard}}}"#)))
            .iter()
            .map(|o| format!("{} ({})", keyboard_shown(&o.keyboard), o.from))
            .collect()
    }

    #[test]
    fn a_keyboard_as_shown() {
        assert_eq!(keyboard_shown(&Keyboard::Ssh), "over SSH");
        assert_eq!(keyboard_shown(&xkb("us", "")), "us");
        assert_eq!(keyboard_shown(&xkb("de", "nodeadkeys")), "de (nodeadkeys)");
    }

    #[test]
    fn every_place_of_a_keyboard_in_order() {
        // autorewritten
        // Written in the dump in another order than they are offered in.
        assert_eq!(
            offered(
                r#"{"desktop": [{"layouts": [{"layout": "l6"}, {"layout": "l7", "variant": "v"}]},
                                {"layouts": [{"layout": "l8"}]}],
                    "prompts": [{"xkb": {"layout": "l4"}}, {"xkb": {"layout": "l5"}}],
                    "boot_prompt": {"xkb": {"layout": "l3"}},
                    "xkb": {"layout": "l2"},
                    "canonical": {"layout": "l1", "variant": "v", "from": "xkb"},
                    "at_setup": {"layout": "l9"}}"#
            ),
            [
                "l1 (v) (the system's keyboard)",
                "l2 (the X11 default)",
                "l3 (the start-up passphrase prompt)",
                "l4 (a start-up passphrase prompt)",
                "l5 (a start-up passphrase prompt)",
                "l6 (a user's desktop)",
                "l7 (v) (a user's desktop)",
                "l8 (a user's desktop)",
            ]
        );
    }

    #[test]
    fn each_keyboard_once_from_its_first_place() {
        // autorewritten
        let (de, us) = (
            r#"{"layout": "de"}"#,
            r#"{"layout": "us", "variant": "intl"}"#,
        );
        assert_eq!(
            offered(&format!(
                r#"{{"xkb": {de}, "boot_prompt": {{"xkb": {us}}}, "prompts": [{{"xkb": {de}}}, {{"xkb": {us}}}],
                    "desktop": [{{"layouts": [{us}, {{"layout": "us"}}, {{"layout": "de", "variant": "intl"}}, {de}]}}]}}"#
            )),
            [
                "de (the X11 default)",
                "us (intl) (the start-up passphrase prompt)",
                // Another variant, or another layout, is another keyboard.
                "us (a user's desktop)",
                "de (intl) (a user's desktop)",
            ]
        );
    }

    #[test]
    fn the_machines_own_keyboard_may_be_the_consoles() {
        // autorewritten
        for (from, said) in [
            (r#""console""#, "the console's keymap"),
            (r#""Console""#, "the system's keyboard"),
            (r#""consoles""#, "the system's keyboard"),
            ("null", "the system's keyboard"),
        ] {
            let own = format!(r#"{{"canonical": {{"layout": "de", "from": {from}}}}}"#);
            assert_eq!(offered(&own), [format!("de ({said})")], "{from}");
        }
    }

    #[test]
    fn only_xkb_names_are_offered() {
        // autorewritten
        let (longest, too_long) = ("x".repeat(32), "x".repeat(33));
        // As a layout, and as a variant.
        for name in ["az", "a0", "09", "a_b", "a-b", &longest] {
            for (layout, variant) in [(name, ""), ("us", name)] {
                let dump = format!(
                    r#"{{"keyboard": {{"xkb": {{"layout": "{layout}", "variant": "{variant}"}}}}}}"#
                );
                let want = KeyboardOffer {
                    keyboard: xkb(layout, variant),
                    from: "the X11 default".into(),
                };
                assert_eq!(keyboards(&json(&dump)), [want], "{dump}");
            }
        }
        // Those just outside each range of characters among them.
        let bad = "` { / : ^ , . A Z é (x)".split(' ');
        for name in bad.chain(["de latin1", &too_long]) {
            for (layout, variant) in [(name, ""), ("us", name)] {
                let xkb = format!(r#"{{"xkb": {{"layout": "{layout}", "variant": "{variant}"}}}}"#);
                assert!(offered(&xkb).is_empty(), "{xkb}");
            }
        }
    }

    #[test]
    fn a_keyboard_needs_a_layout_but_no_variant() {
        // autorewritten
        for variant in ["", r#", "variant": null"#, r#", "variant": 7"#] {
            let us = format!(r#"{{"xkb": {{"layout": "us"{variant}}}}}"#);
            assert_eq!(offered(&us), ["us (the X11 default)"], "{us}");
        }
        for layout in [
            "",
            r#""layout": null, "#,
            r#""layout": "", "#,
            r#""layout": 7, "#,
        ] {
            let none = format!(r#"{{"xkb": {{{layout}"variant": "intl"}}}}"#);
            assert!(offered(&none).is_empty(), "{none}");
        }
    }

    #[test]
    fn a_damaged_place_hides_no_other() {
        // autorewritten
        for whole in [
            "{}",
            "[]",
            "7",
            r#"{"keyboard": null}"#,
            r#"{"keyboard": [{"layout": "us"}]}"#,
        ] {
            assert!(keyboards(&json(whole)).is_empty(), "{whole}");
        }
        assert_eq!(
            offered(
                r#"{"canonical": "de", "xkb": null, "boot_prompt": [],
                    "prompts": [null, {}, {"xkb": 7}, {"xkb": {"layout": "fr"}}],
                    "desktop": [7, {"layouts": {"layout": "it"}}, {"layouts": [null, {"layout": "D E"}, {"layout": "es"}]}]}"#
            ),
            ["fr (a start-up passphrase prompt)", "es (a user's desktop)"]
        );
    }

    // ---- the LUKS volumes

    /// A dump of the partition vda3 alone, its LUKS volume u3 with these
    /// MEMBERS more.
    fn vda3(members: &str) -> Value {
        json(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "partitions": [
                {{"name": "vda3", "content": {{"type": "crypto_LUKS", "uuid": "u3", {members}}}}}]}}]}}}}"#
        ))
    }

    /// That volume as listed.
    fn vol(version: &str, usable: &[&str], machine: &[(&str, &str)]) -> Luks {
        // autorewritten
        Luks {
            name: "vda3".into(),
            version: version.into(),
            uuid: "u3".into(),
            usable: usable.iter().map(ToString::to_string).collect(),
            machine: machine
                .iter()
                .map(|&(slot, kind)| (slot.into(), kind.into()))
                .collect(),
        }
    }

    #[test]
    fn luks_volumes_on_every_kind_of_device_in_order() {
        // autorewritten
        // All of one UUID, and each listed all the same.  A whole disk's volume
        // comes before its partitions'.
        let layout = r#"{"storage": {
            "other_devices": [{"name": "nbd0", "content": LUKS}],
            "loop_devices": [{"name": "loop0", "content": LUKS}],
            "dm_devices": [{"name": "dm-0", "content": LUKS}, {"name": "dm-1", "content": LUKS}],
            "md_arrays": [{"name": "md0", "content": LUKS}],
            "zfs_pools": [{"name": "zd0", "content": LUKS}],
            "disks": [
                {"name": "sda", "partitions": [{"name": "sda1", "content": LUKS}], "content": LUKS},
                {"name": "sdb", "partitions": [
                    {"name": "sdb1", "content": {"type": "ext4", "uuid": "u"}},
                    {"name": "sdb2", "content": {"type": "crypto_luks", "uuid": "u"}},
                    {"name": "sdb3", "content": {"version": "2", "uuid": "u"}},
                    {"name": "sdb4", "content": null},
                    {"name": "sdb5"},
                    {"name": "sdb6", "content": LUKS},
                    {"name": "sdb7", "content": LUKS}]}]}}"#
            .replace("LUKS", r#"{"type": "crypto_LUKS", "uuid": "u"}"#);
        let found: Vec<String> = luks(&json(&layout)).into_iter().map(|v| v.name).collect();
        assert_eq!(
            found,
            [
                "sda", "sda1", "sdb6", "sdb7", "md0", "dm-0", "dm-1", "loop0", "nbd0"
            ]
        );
    }

    #[test]
    fn a_machines_token_takes_its_keyslot_from_the_usable_ones() {
        // autorewritten
        let listed = |token: &str| {
            luks(&vda3(&format!(
                r#""version": "2", "keyslots": [{{"id": "0"}}, {{"id": "1"}}], "tokens": [{token}]"#
            )))
        };
        for kind in ["systemd-tpm2", "systemd-fido2", "systemd-pkcs11", "clevis"] {
            let token = format!(r#"{{"type": "{kind}", "keyslots": ["1"]}}"#);
            assert_eq!(listed(&token), [vol("2", &["0"], &[("1", kind)])], "{kind}");
        }
        // A person has the recovery key, and it isn't known who has the others.
        for token in [
            "",
            r#"{"type": "systemd-recovery", "keyslots": ["1"]}"#,
            r#"{"type": "luks2-keyring", "keyslots": ["1"]}"#,
            r#"{"type": "Clevis", "keyslots": ["1"]}"#,
            r#"{"keyslots": ["1"]}"#,
        ] {
            assert_eq!(listed(token), [vol("2", &["0", "1"], &[])], "{token}");
        }
    }

    #[test]
    fn luks2_keyslots_in_the_order_of_the_dump() {
        // autorewritten
        for (members, usable, machine) in [
            // Not in the tokens' order; one that two tokens hold is the first's.
            (
                r#""keyslots": [{"id": "2"}, {"id": "0"}, {"id": "3"}, {"id": "1"}], "tokens": [
                    {"type": "systemd-recovery", "keyslots": ["2"]},
                    {"type": "clevis", "keyslots": ["1", "2"]},
                    {"type": "systemd-tpm2", "keyslots": ["2", "9"]}]"#,
                &["0", "3"][..],
                &[("2", "clevis"), ("1", "clevis")][..],
            ),
            // One that is there twice is listed twice.
            (
                r#""keyslots": [{"id": "0"}, {"id": "1"}, {"id": "0"}, {"id": "1"}],
                   "tokens": [{"type": "clevis", "keyslots": ["1"]}]"#,
                &["0", "0"],
                &[("1", "clevis"), ("1", "clevis")],
            ),
            // Told apart by the whole text of their numbers.
            (
                r#""keyslots": [{"id": "1"}, {"id": "10"}, {"id": "100"}, {"id": "010"}],
                   "tokens": [{"type": "clevis", "keyslots": ["10"]}]"#,
                &["1", "100", "010"],
                &[("10", "clevis")],
            ),
            // A number is as good as its text; anything else is no keyslot.
            (
                r#""keyslots": [{"id": -4}, {"id": 1.5}, {"id": null}, {}, 5, {"id": 1}, {"id": "2"},
                       {"id": 18446744073709551615}],
                   "tokens": [{"type": "clevis", "keyslots": [null, "1", 2]}]"#,
                &["18446744073709551615"],
                &[("1", "clevis"), ("2", "clevis")],
            ),
            // No keyslots in the dump: LUKS1's count means nothing here.
            (r#""keyslots": null, "keyslots_active": 2"#, &[], &[]),
        ] {
            let layout = vda3(&format!(r#""version": "2", {members}"#));
            assert_eq!(luks(&layout), [vol("2", usable, machine)], "{members}");
        }
    }

    #[test]
    fn a_luks1_volume_has_its_count_alone() {
        // autorewritten
        for (members, usable) in [
            (
                r#""keyslots_active": 2"#,
                &["0 of 2 active", "1 of 2 active"][..],
            ),
            (r#""keyslots_active": 0"#, &[]),
            (r#""keyslots_active": "2""#, &[]),
            (r#""keyslots": [{"id": "0"}]"#, &[]),
            (
                r#""keyslots_active": 1, "keyslots": [{"id": "0"}], "tokens": [{"type": "clevis", "keyslots": ["0"]}]"#,
                &["0 of 1 active"],
            ),
        ] {
            let layout = vda3(&format!(r#""version": "1", {members}"#));
            assert_eq!(luks(&layout), [vol("1", usable, &[])], "{members}");
        }
        // LUKS1 has 8 keyslots: a higher count is damage, and tells nothing.
        for (count, said) in [(u64::MAX, "?"), (9, "?"), (8, "8")] {
            let layout = vda3(&format!(r#""version": "1", "keyslots_active": {count}"#));
            let lines = luks_lines(&luks(&layout));
            let want = format!("LUKS1 volume vda3 (UUID u3): {said} active keyslot(s)");
            assert_eq!(lines[0], want, "{count}");
            // Never that no passphrase opens it.
            assert_eq!(drive_luks_lines(&layout, "u3"), [TYPED], "{count}");
        }
    }

    #[test]
    fn what_the_dump_doesnt_say_of_a_volume() {
        // autorewritten
        let unsaid = Luks {
            name: "?".into(),
            version: "?".into(),
            uuid: "?".into(),
            usable: vec!["0".into()],
            machine: Vec::new(),
        };
        // A version that isn't text isn't LUKS1's.
        for more in ["", r#", "version": 1, "uuid": 5, "keyslots_active": 3"#] {
            let layout = json(&format!(
                r#"{{"storage": {{"disks": [{{"content": {{"type": "crypto_LUKS", "keyslots": [{{"id": "0"}}]{more}}}}}]}}}}"#
            ));
            assert_eq!(luks(&layout), std::slice::from_ref(&unsaid), "{more}");
        }
        for damaged in [
            "{}",
            "[]",
            r#"{"storage": null}"#,
            r#"{"storage": {"disks": {}, "md_arrays": [null, 7]}}"#,
        ] {
            assert!(luks(&json(damaged)).is_empty(), "{damaged}");
        }
    }

    #[test]
    fn a_line_for_each_volume_then_the_warning() {
        // autorewritten
        let vols = [
            vol("2", &["0", "2"], &[("1", "systemd-tpm2"), ("3", "clevis")]),
            vol("2", &["0"], &[]),
            vol("2", &[], &[("0", "systemd-fido2")]),
            vol("?", &[], &[]),
            vol("1", &["0 of 2 active", "1 of 2 active"], &[]),
            // `luks` gives a LUKS1 volume no such keyslot, but it would be said.
            vol("1", &[], &[("0", "clevis")]),
        ];
        let warning = "A restore opens each volume's kept header with the passphrase it had when that backup was made: change a LUKS passphrase later, and a restore of an older backup asks for the old one";
        assert_eq!(
            luks_lines(&vols),
            [
                "LUKS2 volume vda3 (UUID u3): keyslot(s) 0, 2 open with a passphrase or recovery key; held by machine tokens: 1 (systemd-tpm2), 3 (clevis)",
                "LUKS2 volume vda3 (UUID u3): keyslot(s) 0 open with a passphrase or recovery key",
                "LUKS2 volume vda3 (UUID u3): no keyslot a passphrase or recovery key opens; held by machine tokens: 0 (systemd-fido2)",
                "LUKS? volume vda3 (UUID u3): no keyslot a passphrase or recovery key opens",
                "LUKS1 volume vda3 (UUID u3): 2 active keyslot(s)",
                "LUKS1 volume vda3 (UUID u3): 0 active keyslot(s); held by machine tokens: 0 (clevis)",
                warning,
            ]
        );
        // The warning for one volume as for more, and none for none.
        assert_eq!(luks_lines(&vols[..1])[1..], [warning]);
        assert!(luks_lines(&[]).is_empty());
    }

    /// Decision 11 refuses a run for a LUKS2 volume (run/decide.rs) just when
    /// no keyslot of it is listed here as usable.
    #[test]
    fn a_run_judges_the_keyslots_alike() {
        // autorewritten
        for (keyslots, refused) in [
            (r#"{"id": "1"}"#, true),
            ("", true),
            (r#"{"id": "0"}, {"id": 1}"#, false),
        ] {
            let layout = vda3(&format!(
                r#""version": "2", "keyslots": [{keyslots}], "tokens": [{{"type": "clevis", "keyslots": ["1"]}}]"#
            ));
            let run_refuses = !crate::run::decide::token_only(&layout).is_empty();
            let none_usable = luks(&layout)[0].usable.is_empty();
            assert_eq!((run_refuses, none_usable), (refused, refused), "{keyslots}");
        }
    }

    // ---- an encrypted backup drive

    /// The first note on the drive vda3, that its passphrase is needed.
    const TYPED: &str = "the backup drive is encrypted (LUKS, /dev/vda3): a restore needs its passphrase or recovery key, typed on the rescue stick; a key file or this machine's TPM can't open it there";

    /// The second, where a key file, /etc/bk.key, opens it.
    const KEY_FILE: &str = "this machine opens the backup drive with the key file /etc/bk.key, which the rescue stick doesn't have: be sure you know a passphrase for it too, or add one (`cryptsetup luksAddKey`)";

    #[test]
    fn a_drive_that_a_passphrase_may_open() {
        // autorewritten
        let tpm = r#""tokens": [{"type": "systemd-tpm2", "keyslots": ["1"]}]"#;
        for members in [
            r#""version": "2", "keyslots": [{"id": "0"}]"#,
            // A TPM opens it too.
            &format!(r#""version": "2", "keyslots": [{{"id": "0"}}, {{"id": "1"}}], {tpm}"#),
            r#""version": "1", "keyslots_active": 1"#,
            // Its keyslots not known: never said to have no passphrase.
            r#""version": "1""#,
            &format!(r#""version": "2", {tpm}"#),
        ] {
            assert_eq!(drive_luks_lines(&vda3(members), "u3"), [TYPED], "{members}");
        }
    }

    #[test]
    fn a_drive_that_only_the_machine_opens() {
        // autorewritten
        for (members, held) in [
            (
                r#""version": "2", "keyslots": [{"id": "0"}],
                   "tokens": [{"type": "systemd-tpm2", "keyslots": ["0"]}]"#,
                "systemd-tpm2",
            ),
            // Each type once, in the alphabet's order.
            (
                r#""version": "2", "keyslots": [{"id": "0"}, {"id": "1"}, {"id": "2"}],
                   "tokens": [{"type": "systemd-tpm2", "keyslots": ["0", "2"]}, {"type": "clevis", "keyslots": ["1"]}]"#,
                "clevis, systemd-tpm2",
            ),
        ] {
            // crypttab's key file is not worth a word then.
            let mut full = vda3(members);
            let row = json(r#"[{"device": "UUID=u3", "key_file": "/etc/bk.key"}]"#);
            full.get_mut("storage").unwrap().put("crypttab", row);
            assert_eq!(
                drive_luks_lines(&full, "u3"),
                [format!(
                    "the backup drive is encrypted (LUKS, /dev/vda3) and no passphrase opens it, only keys the rescue stick can't use ({held}): the stick couldn't open it, so a restore would be impossible: add a passphrase or recovery key (`systemd-cryptenroll --recovery-key`) and keep it"
                )],
                "{members}"
            );
        }
    }

    #[test]
    fn the_drive_is_the_first_container_with_its_uuid() {
        // autorewritten
        let full = json(
            r#"{"storage": {"disks": [
                {"name": "sda", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "aa-1"}},
                {"name": "sdb", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "aa-2"}},
                {"name": "sdc", "content": {"type": "crypto_LUKS", "version": "2", "uuid": "AA-2"}}]}}"#,
        );
        for (uuid, at) in [
            ("aa-1", "/dev/sda"),
            ("AA-2", "/dev/sdb"),
            // One that the dump doesn't have, as it was asked for.
            ("Aa-3", "UUID Aa-3"),
        ] {
            assert_eq!(
                drive_luks_lines(&full, uuid),
                [TYPED.replace("/dev/vda3", at)],
                "{uuid}"
            );
        }
    }

    #[test]
    fn the_key_file_that_opens_the_drive() {
        // autorewritten
        let said = |crypttab: &[&str], dmcrypt: &[&str]| {
            let mut full = vda3(r#""version": "2", "keyslots": [{"id": "0"}]"#);
            let storage = full.get_mut("storage").unwrap();
            storage.put("crypttab", json(&format!("[{}]", crypttab.join(","))));
            let entries = dmcrypt.join(",");
            storage.put("dmcrypt", json(&format!(r#"{{"entries": [{entries}]}}"#)));
            drive_luks_lines(&full, "u3")
        };
        let by_uuid = r#"{"device": "UUID=u3", "key_file": "/etc/bk.key"}"#;
        // In any case, and whatever it resolves to.
        let any_case = r#"{"device": "uuid=U3", "key_file": "/etc/bk.key", "resolves_to": "vda4"}"#;
        let resolved =
            r#"{"device": "LABEL=bk", "key_file": "/etc/bk.key", "resolves_to": "vda3"}"#;
        let second = r#"{"device": "UUID=u3", "key_file": "/second", "resolves_to": "vda3"}"#;
        let asks = r#"{"device": "UUID=u3", "key_file": null, "resolves_to": "vda3"}"#;
        let other = r#"{"device": "UUID=u4", "key_file": "/r.key", "resolves_to": "vda4"}"#;
        for (crypttab, dmcrypt) in [
            (&[by_uuid][..], &[][..]),
            (&[any_case], &[]),
            (&[resolved], &[]),
            (&[], &[by_uuid]),
            (&[], &[resolved]),
            // The first that has one, crypttab's before dmcrypt's.
            (&["7", "{}", other, asks, by_uuid, second], &[]),
            (&[resolved, second], &[]),
            (&[by_uuid], &[second]),
            (&[asks], &[by_uuid]),
        ] {
            assert_eq!(
                said(crypttab, dmcrypt),
                [TYPED, KEY_FILE],
                "{crypttab:?} {dmcrypt:?}"
            );
        }
        for row in [
            asks,
            other,
            r#"{"device": "UUID=u3", "key_file": 7}"#,
            r#"{"device": "u3", "key_file": "/r.key"}"#,
            r#"{"device": "PARTUUID=u3", "key_file": "/r.key"}"#,
            r#"{"device": "UUID=u33", "key_file": "/r.key"}"#,
            r#"{"device": "LABEL=bk", "key_file": "/r.key", "resolves_to": "VDA3"}"#,
        ] {
            assert_eq!(said(&[row], &[row]), [TYPED], "{row}");
        }
    }

    #[test]
    fn the_key_file_of_a_drive_that_the_dump_doesnt_have() {
        // autorewritten
        let full = json(
            r#"{"storage": {"crypttab": [
                {"device": "LABEL=x", "key_file": "/r.key"},
                {"device": "LABEL=y", "key_file": "/r.key", "resolves_to": null},
                {"device": "UUID=u3", "key_file": "/etc/bk.key"}]}}"#,
        );
        assert_eq!(
            drive_luks_lines(&full, "u3"),
            [&TYPED.replace("/dev/vda3", "UUID u3"), KEY_FILE]
        );
    }
}
