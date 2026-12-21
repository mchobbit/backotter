//! What setup offers from the dump: the keyboards (Setup step 6) and the
//! LUKS volumes' keyslots (step 8, decision 11).  Pure, over the layout.

use crate::config::Keyboard;
use bko_holt::json::Value;

/// One keyboard offered, with where the dump found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyboardOffer {
    pub keyboard: Keyboard,
    pub from: String,
}

/// `de (nodeadkeys)`, `us`, `over SSH`.
pub fn keyboard_shown(k: &Keyboard) -> String {
    match k {
        Keyboard::Ssh => "over SSH".into(),
        Keyboard::Xkb { layout, variant } if variant.is_empty() => layout.clone(),
        Keyboard::Xkb { layout, variant } => format!("{layout} ({variant})"),
    }
}

fn xkb_of(v: &Value) -> Option<Keyboard> {
    let layout = v.get_str("layout").filter(|l| !l.is_empty())?;
    let variant = v.get_str("variant").unwrap_or("");
    // XKB names only, as config.json keeps them: the dump's `xkb_name`
    // rules (lower case, digits, '_', '-'), at most 32 bytes.
    let ok = |s: &str| {
        s.len() <= 32
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    };
    if !ok(layout) || !ok(variant) {
        return None;
    }
    Some(Keyboard::Xkb {
        layout: layout.to_string(),
        variant: variant.to_string(),
    })
}

/// The dump's keyboard layouts, in XKB names, each once: the machine's
/// own (`keyboard.canonical`, which is the console's keymap turned into
/// XKB's names by the dump's kbd-model-map rows when no XKB layout is
/// set), the X11 default, the start-up prompt's and the prompts', then
/// the users' desktop layouts (`--keyboard-desktop`).  "Over SSH" is
/// always offered beside them by the asker.
pub fn keyboards(layout: &Value) -> Vec<KeyboardOffer> {
    let k = layout.get("keyboard");
    let mut out: Vec<KeyboardOffer> = Vec::new();
    let mut push = |kb: Option<Keyboard>, from: &str| {
        if let Some(kb) = kb {
            if !out.iter().any(|o| o.keyboard == kb) {
                out.push(KeyboardOffer {
                    keyboard: kb,
                    from: from.to_string(),
                });
            }
        }
    };
    let Some(k) = k else {
        return out;
    };
    let canonical_from = k.str_at(&["canonical", "from"]).unwrap_or("");
    push(
        k.get("canonical").and_then(xkb_of),
        if canonical_from == "console" {
            "the console's keymap"
        } else {
            "the system's keyboard"
        },
    );
    push(k.get("xkb").and_then(xkb_of), "the X11 default");
    push(
        k.at(&["boot_prompt", "xkb"]).and_then(xkb_of),
        "the start-up passphrase prompt",
    );
    for p in k.arr_at(&["prompts"]) {
        push(
            p.get("xkb").and_then(xkb_of),
            "a start-up passphrase prompt",
        );
    }
    for d in k.arr_at(&["desktop"]) {
        for l in d.arr_at(&["layouts"]) {
            push(xkb_of(l), "a user's desktop");
        }
    }
    out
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

/// Every LUKS volume of LAYOUT with its keyslots, as decision 11 judges
/// them (run/decide.rs `token_only`): a keyslot a `systemd-tpm2`,
/// `systemd-fido2`, `systemd-pkcs11` or clevis token holds isn't usable;
/// a `systemd-recovery` one is.  LUKS1: its active keyslots' count.
pub fn luks(layout: &Value) -> Vec<Luks> {
    let mut devs: Vec<&Value> = Vec::new();
    for disk in layout.arr_at(&["storage", "disks"]) {
        devs.push(disk);
        devs.extend(disk.arr_at(&["partitions"]));
    }
    for k in ["md_arrays", "dm_devices", "loop_devices", "other_devices"] {
        devs.extend(layout.arr_at(&["storage", k]));
    }
    let word = |v: &Value| {
        v.as_str()
            .map(str::to_string)
            .or_else(|| v.as_u64().map(|n| n.to_string()))
    };
    let mut out = Vec::new();
    for d in devs {
        let Some(c) = d.get("content") else { continue };
        if c.get_str("type") != Some("crypto_LUKS") {
            continue;
        }
        let version = c.get_str("version").unwrap_or("?").to_string();
        let mut l = Luks {
            name: d.get_str("name").unwrap_or("?").to_string(),
            uuid: c.get_str("uuid").unwrap_or("?").to_string(),
            version: version.clone(),
            usable: Vec::new(),
            machine: Vec::new(),
        };
        if version == "1" {
            let n = c.get_u64("keyslots_active").unwrap_or(0);
            l.usable = (0..n).map(|i| format!("{i} of {n} active")).collect();
            out.push(l);
            continue;
        }
        let mut machine: Vec<(String, String)> = Vec::new();
        for t in c.arr_at(&["tokens"]) {
            let ty = t.get_str("type").unwrap_or("?");
            if bko_holt::source::parse::MACHINE_TOKENS.contains(&ty) {
                for k in t.arr_at(&["keyslots"]).iter().filter_map(word) {
                    machine.push((k, ty.to_string()));
                }
            }
        }
        for s in c
            .arr_at(&["keyslots"])
            .iter()
            .filter_map(|k| k.get("id").and_then(word))
        {
            match machine.iter().find(|(k, _)| *k == s) {
                Some((_, ty)) => l.machine.push((s, ty.clone())),
                None => l.usable.push(s),
            }
        }
        out.push(l);
    }
    out
}

/// Setup's lines for VOLS: each volume's usable keyslots, and what a
/// restore asks for.
pub fn luks_lines(vols: &[Luks]) -> Vec<String> {
    let mut out = Vec::new();
    for v in vols {
        let usable = if v.version == "1" {
            format!("{} active keyslot(s)", v.usable.len())
        } else if v.usable.is_empty() {
            "no keyslot a passphrase or recovery key opens".to_string()
        } else {
            format!(
                "keyslot(s) {} open with a passphrase or recovery key",
                v.usable.join(", ")
            )
        };
        let machine = if v.machine.is_empty() {
            String::new()
        } else {
            format!(
                "; held by machine tokens: {}",
                v.machine
                    .iter()
                    .map(|(k, t)| format!("{k} ({t})"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        out.push(format!(
            "LUKS{} volume {} (UUID {}): {usable}{machine}",
            v.version, v.name, v.uuid
        ));
    }
    if !vols.is_empty() {
        out.push(
            "A restore opens each volume's kept header with the passphrase it had when that backup was made: change a LUKS passphrase later, and a restore of an older backup asks for the old one".to_string(),
        );
    }
    out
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
}
