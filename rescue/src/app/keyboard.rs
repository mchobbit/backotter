//! The keyboard (rescue-screens.md, "The keyboard offer", "Keyboard
//! layout"): US English until changed; the machine's own layout offered
//! once before the first password, never applied by itself.
//!
//! - Layouts are XKB names (layout and variant), as the dump records
//!   them (`keyboard.canonical`, RT10l).  `stick --json` passes on
//!   system.json's own section, or the dump's in its layout until the
//!   backup tool writes one; a machine whose backup has neither (a dump
//!   from before RT10l) gets no offer, and the keyboard line says the
//!   backup doesn't say.
//! - Changing it: on Linux, `ckbcomp -layout L [-variant V]` compiles the
//!   layout to a console keymap and `loadkeys` loads it.  The BSDs' and
//!   illumos's tools need the mapping table (open question 11, `NATIVE`
//!   below, empty until it is decided), so there, as on Haiku, the stick
//!   can't change it: no offer, no < Keyboard >, and the keyboard line
//!   names the backup's layout so it can be set by hand.
//! - Never over ssh (the layout is the client's) or on a serial console
//!   (the terminal's).

use crate::json::Value;

/// One layout the Keyboard screen lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub layout: &'static str,
    pub variant: Option<&'static str>,
    pub name: &'static str,
}

const fn l(layout: &'static str, variant: Option<&'static str>, name: &'static str) -> Layout {
    Layout { layout, variant, name }
}

/// The stick's default (open question 5, decided 2026-11-24).
pub const US: Layout = l("us", None, "English (US)");

/// The layouts listed, in this order after the one set now and the
/// machine's own.  XKB's names: the UK's is `gb`.
pub const LAYOUTS: &[Layout] = &[
    US,
    l("de", Some("nodeadkeys"), "German, no dead keys"),
    l("de", None, "German"),
    l("gb", None, "English (UK)"),
    l("fr", None, "French (AZERTY)"),
    l("be", None, "Belgian"),
    l("es", None, "Spanish"),
    l("it", None, "Italian"),
    l("ch", None, "Swiss German"),
    l("ch", Some("fr"), "Swiss French"),
    l("pt", None, "Portuguese"),
    l("br", None, "Portuguese (Brazil)"),
    l("nl", None, "Dutch"),
    l("se", None, "Swedish"),
    l("no", None, "Norwegian"),
    l("dk", None, "Danish"),
    l("fi", None, "Finnish"),
    l("pl", None, "Polish"),
    l("cz", None, "Czech"),
    l("hu", None, "Hungarian"),
    l("ru", None, "Russian"),
    l("us", Some("intl"), "English (US, international)"),
    l("us", Some("dvorak"), "English (Dvorak)"),
    l("ca", None, "French (Canada)"),
    l("latam", None, "Spanish (Latin America)"),
    l("tr", None, "Turkish"),
];

/// XKB names to the BSDs' and illumos's own (open question 11): who
/// writes the table, where it lives and what a variant with no
/// counterpart does is undecided, so it is empty, and those sticks don't
/// change the layout.
pub const NATIVE: &[(&str, Option<&str>, &str, &str)] = &[];

/// Where the layout set now came from, for the keyboard line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum From {
    Default,
    Backup(String),
    Chosen,
}

/// An XKB layout and variant as the dump gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Xkb {
    pub layout: String,
    pub variant: Option<String>,
}

impl Xkb {
    pub fn of(l: &Layout) -> Xkb {
        Xkb { layout: l.layout.to_string(), variant: l.variant.map(str::to_string) }
    }

    /// The table's row, if it has one.
    pub fn row(&self) -> Option<&'static Layout> {
        LAYOUTS.iter().find(|r| r.layout == self.layout && r.variant == self.variant.as_deref())
    }

    /// `German (de, nodeadkeys)`, `English (US)`, or the XKB names alone
    /// for a layout the table hasn't.
    pub fn name(&self) -> String {
        let names = match &self.variant {
            Some(v) => format!("{}, {v}", self.layout),
            None => self.layout.clone(),
        };
        if *self == Xkb::of(&US) {
            return US.name.to_string();
        }
        match LAYOUTS.iter().find(|r| r.layout == self.layout && r.variant.is_none()) {
            Some(base) => format!("{} ({names})", base.name.split(',').next().unwrap_or(base.name)),
            None => names,
        }
    }

    /// The base layout's name alone: `German`.
    pub fn short(&self) -> String {
        LAYOUTS
            .iter()
            .find(|r| r.layout == self.layout && r.variant.is_none())
            .map(|r| r.name.to_string())
            .unwrap_or_else(|| self.layout.clone())
    }
}

fn xkb_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// The layout a machine's backup names (`keyboard.canonical`), when it
/// names one in XKB's form.
pub fn canonical(kb: Option<&Value>) -> Option<Xkb> {
    let c = kb?.get("canonical")?;
    let layout = c.get_str("layout").filter(|l| xkb_name(l))?.to_string();
    let variant = c.get_str("variant").filter(|v| xkb_name(v)).map(str::to_string);
    Some(Xkb { layout, variant })
}

/// The other layouts its users' desktops had, in order (`desktop[].layouts`).
pub fn desktop(kb: Option<&Value>) -> Vec<Xkb> {
    let mut v: Vec<Xkb> = Vec::new();
    for d in kb.map(|k| k.arr_at(&["desktop"])).unwrap_or(&[]) {
        for x in d.arr_at(&["layouts"]) {
            if let Some(l) = x.get_str("layout").filter(|l| xkb_name(l)) {
                let k = Xkb { layout: l.to_string(), variant: x.get_str("variant").filter(|v| xkb_name(v)).map(str::to_string) };
                if !v.contains(&k) {
                    v.push(k);
                }
            }
        }
    }
    v
}

/// The layout the machine's start-up prompt takes the disk passphrase in
/// (`keyboard.boot_prompt`, RT10l; rescue-screens.md, "The keyboard at
/// start-up"): the dump's own answer in XKB's names (`xkb`) when it gives
/// one; else US where no map is loaded there (`us_fallback`, and
/// FreeBSD's loader and OpenBSD's boot, which are US by nature), the
/// console's own layout where the prompt loads one (`native` named);
/// None where the dump doesn't say (`where` `none`: nothing is asked at
/// start-up; a builder bko-holt doesn't know; two prompts in different
/// layouts, holt-json.md's open question 34; every dump before RT10l).
/// `where` `system` (a container the running system opens) gives its
/// `xkb`, the console's map.
pub fn boot_prompt(kb: Option<&Value>) -> Option<Xkb> {
    let b = kb?.get("boot_prompt").filter(|b| !b.is_null())?;
    if let Some(x) = b.get("xkb") {
        if let Some(layout) = x.get_str("layout").filter(|l| xkb_name(l)) {
            let variant = x.get_str("variant").filter(|v| xkb_name(v)).map(str::to_string);
            return Some(Xkb { layout: layout.to_string(), variant });
        }
    }
    if b.get_bool("us_fallback") == Some(true) || matches!(b.get_str("where"), Some("loader" | "boot")) {
        return Some(Xkb::of(&US));
    }
    if b.get("native").is_some_and(|n| !n.is_null()) {
        return canonical(kb);
    }
    None
}

/// What the start-up prompts say of one passphrase.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    /// Every prompt that asks it takes this layout.
    Layout(Xkb),
    /// It is asked at prompts of different layouts (GRUB's US, then the
    /// initramfs's German), in their order.
    Differ(Vec<Xkb>),
    /// The dump doesn't say.
    Unknown,
    /// No start-up prompt asks it: the dump's `prompts` lists every one
    /// and names it in none (crypttab's `noauto`, a ZFS key read later, a
    /// GELI or softraid volume attached by hand).  It is typed later, in
    /// whatever layout is set then.
    NotAtStart,
}

/// The layout the start-up prompts take the passphrase of a plan key in
/// (holt-json.md's open question 34): the dump's `prompts` entries of its
/// kind (a kept header's is `luks`) that name one of its `names` or sit on
/// one of its `devices`.  A dump without `prompts` (before it, or null:
/// not known) gives `boot_prompt`'s one answer, as before.  A list that
/// names none of them says no start-up prompt asks it (review of open
/// question 34).  One entry whose layout isn't known makes it unknown.
pub fn key_prompt(kb: Option<&Value>, kind: &str, names: &[String], devices: &[String]) -> At {
    let kind = if kind == "luks_kept_header" { "luks" } else { kind };
    let Some(listed) = kb.and_then(|k| k.get("prompts")).and_then(Value::as_array) else {
        return boot_prompt(kb).map_or(At::Unknown, At::Layout);
    };
    let mine: Vec<&Value> = listed
        .iter()
        .filter(|e| e.get_str("kind") == Some(kind))
        .filter(|e| e.get_str("name").is_some_and(|n| names.iter().any(|x| x == n)) || e.get_str("device").is_some_and(|d| devices.iter().any(|x| x == d)))
        .collect();
    if mine.is_empty() {
        return At::NotAtStart;
    }
    let mut seen: Vec<Xkb> = Vec::new();
    for e in mine {
        let Some(layout) = e.get("xkb").and_then(|x| x.get_str("layout")).filter(|l| xkb_name(l)) else { return At::Unknown };
        let x = Xkb { layout: layout.to_string(), variant: e.get("xkb").and_then(|x| x.get_str("variant")).filter(|v| xkb_name(v)).map(str::to_string) };
        if !seen.contains(&x) {
            seen.push(x);
        }
    }
    if seen.len() == 1 {
        At::Layout(seen.remove(0))
    } else {
        At::Differ(seen)
    }
}

/// The keyboard as it is now.
#[derive(Clone, Debug)]
pub struct Keyboard {
    pub set: Xkb,
    pub from: From,
    /// This stick can change the layout here (a screen console, with the
    /// tools).
    pub can_change: bool,
    /// The machines (install IDs) the offer was made for: once each.
    pub offered: Vec<String>,
}

impl Keyboard {
    pub fn new(can_change: bool) -> Keyboard {
        Keyboard { set: Xkb::of(&US), from: From::Default, can_change, offered: Vec::new() }
    }
}

/// The commands that set a layout: Linux's `ckbcomp`, whose keymap then
/// goes to `loadkeys` (its path given after it is written).
pub const CKBCOMP: &str = "ckbcomp";
pub const LOADKEYS: &str = "loadkeys";

pub fn ckbcomp_args(x: &Xkb) -> Vec<String> {
    let mut a = vec!["-layout".to_string(), x.layout.clone()];
    if let Some(v) = &x.variant {
        a.push("-variant".to_string());
        a.push(v.clone());
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_the_dump() {
        assert_eq!(Xkb::of(&US).name(), "English (US)");
        let de = Xkb { layout: "de".into(), variant: Some("nodeadkeys".into()) };
        assert_eq!(de.name(), "German (de, nodeadkeys)");
        assert_eq!(de.short(), "German");
        assert_eq!(Xkb { layout: "xx".into(), variant: None }.name(), "xx");
        let kb = crate::json::parse(
            r#"{"canonical": {"layout": "de", "variant": "nodeadkeys", "from": "xkb"},
                "desktop": [{"source": "kxkbrc", "layouts": [{"layout": "de", "variant": "nodeadkeys"}, {"layout": "us", "variant": null}]}]}"#,
        )
        .unwrap();
        assert_eq!(canonical(Some(&kb)), Some(de.clone()));
        assert_eq!(desktop(Some(&kb)), vec![de, Xkb::of(&US)]);
        let bad = crate::json::parse(r#"{"canonical": {"layout": "de; rm -rf /", "variant": null}}"#).unwrap();
        assert_eq!(canonical(Some(&bad)), None);
        assert_eq!(canonical(None), None);
        assert!(LAYOUTS.iter().all(|l| xkb_name(l.layout) && l.variant.is_none_or(xkb_name)));
        assert!(NATIVE.is_empty(), "open question 11 decides the table");
    }

    #[test]
    fn the_start_up_prompts_layout() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        let de = r#""canonical": {"layout": "de", "variant": null}"#;
        // Debian's initramfs without KEYMAP=y: US whatever the console has.
        assert_eq!(boot_prompt(Some(&kb(&format!(r#"{{{de}, "boot_prompt": {{"where": "initramfs", "us_fallback": true, "native": null}}}}"#)))), Some(Xkb::of(&US)));
        // FreeBSD's loader and OpenBSD's boot are US by nature.
        for w in ["loader", "boot"] {
            assert_eq!(boot_prompt(Some(&kb(&format!(r#"{{{de}, "boot_prompt": {{"where": "{w}", "us_fallback": false, "native": null}}}}"#)))), Some(Xkb::of(&US)));
        }
        // A prompt that loads the console's map: the backup's layout.
        let native = kb(&format!(r#"{{{de}, "boot_prompt": {{"where": "initramfs", "us_fallback": false, "native": "de-latin1"}}}}"#));
        assert_eq!(boot_prompt(Some(&native)), Some(Xkb { layout: "de".into(), variant: None }));
        // The dump doesn't say (every dump before RT10l): not known.
        assert_eq!(boot_prompt(Some(&kb(&format!("{{{de}}}")))), None);
        assert_eq!(boot_prompt(Some(&kb(&format!(r#"{{{de}, "boot_prompt": null}}"#)))), None);
        assert_eq!(boot_prompt(Some(&kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": false, "native": null}}"#))), None);
        assert_eq!(boot_prompt(None), None);
    }

    /// bko-holt's sections as RT10l writes them (holt/tests/fixtures/
    /// dump-sections-json): `boot_prompt.xkb` is the prompt's layout.
    #[test]
    fn the_start_up_prompt_as_bko_holt_writes_it() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        // Arch, mkinitcpio's keymap hook: the console's map at the prompt.
        let arch = kb(r#"{"boot_prompt": {"where": "initramfs", "builder": "mkinitcpio", "native": "de-latin1-nodeadkeys", "us_fallback": false, "why": "mkinitcpio HOOKS has keymap", "xkb": {"layout": "de", "variant": "nodeadkeys"}},
                          "canonical": {"layout": "de", "variant": "nodeadkeys", "from": "console"}, "notes": []}"#);
        assert_eq!(boot_prompt(Some(&arch)), Some(Xkb { layout: "de".into(), variant: Some("nodeadkeys".into()) }));
        // Debian, initramfs-tools with KEYMAP=y: setupcon's map, no native name.
        let deb = kb(r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": false, "why": "initramfs.conf KEYMAP=y", "xkb": {"layout": "fr", "variant": null}},
                         "canonical": {"layout": "fr", "variant": null, "from": "xkb"}}"#);
        assert_eq!(boot_prompt(Some(&deb)), Some(Xkb { layout: "fr".into(), variant: None }));
        // Nothing asked at start-up, or a builder bko-holt doesn't know.
        let none = kb(r#"{"boot_prompt": {"where": "none", "builder": null, "native": null, "us_fallback": null, "why": "no encrypted container asks for a passphrase at start-up", "xkb": null}}"#);
        assert_eq!(boot_prompt(Some(&none)), None);
        // Asked by the running system after start-up (review of RT10l): the
        // console's map.
        let sys = kb(r#"{"boot_prompt": {"where": "system", "builder": null, "native": null, "us_fallback": false, "why": "home_crypt: asked after start-up, with the console's map", "xkb": {"layout": "de", "variant": null}}}"#);
        assert_eq!(boot_prompt(Some(&sys)), Some(Xkb { layout: "de".into(), variant: None }));
        // Two prompts in different layouts: no answer, so no offer.
        let two = kb(r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": null, "why": "two start-up prompts in different layouts: initramfs us (...), then the running system de (...)", "xkb": null},
                         "canonical": {"layout": "de", "variant": null, "from": "xkb"}}"#);
        assert_eq!(boot_prompt(Some(&two)), None);
        // A layout that isn't XKB's form is no answer.
        let bad = kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": null, "native": null, "xkb": {"layout": "de; reboot", "variant": null}}}"#);
        assert_eq!(boot_prompt(Some(&bad)), None);
    }

    /// Open question 34: each key's layout from `prompts`.
    #[test]
    fn each_key_from_the_prompts() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let us = Xkb::of(&US);
        let de = Xkb { layout: "de".into(), variant: None };
        let two = kb(r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": null, "why": "two start-up prompts in different layouts", "xkb": null},
            "prompts": [{"kind": "luks", "name": "cryptroot", "uuid": null, "device": "vda2", "where": "initramfs", "xkb": {"layout": "us", "variant": null}},
                        {"kind": "luks", "name": "home_crypt", "uuid": null, "device": "vdb1", "where": "system", "xkb": {"layout": "de", "variant": null}},
                        {"kind": "zfs", "name": "tank/secret", "uuid": null, "device": null, "where": "system", "xkb": null}]}"#);
        let k = Some(&two);
        // By name, by device; a kept header's is luks.
        assert_eq!(key_prompt(k, "luks", &v(&["cryptroot"]), &v(&[])), At::Layout(us.clone()));
        assert_eq!(key_prompt(k, "luks_kept_header", &v(&["x"]), &v(&["vdb1"])), At::Layout(de.clone()));
        // One group of both: they differ, in the prompts' order.
        assert_eq!(key_prompt(k, "luks", &v(&["cryptroot", "home_crypt"]), &v(&["vda2", "vdb1"])), At::Differ(vec![us.clone(), de.clone()]));
        // Another kind's entry of that name isn't it: no prompt asks a
        // GELI key here.  An unknown layout is unknown.
        assert_eq!(key_prompt(k, "geli", &v(&["cryptroot"]), &v(&["vda2"])), At::NotAtStart);
        assert_eq!(key_prompt(k, "zfs", &v(&["tank/secret"]), &v(&[])), At::Unknown);
        // No `prompts` (a dump before it), or null (not known):
        // boot_prompt's.
        let one = kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}}"#);
        assert_eq!(key_prompt(Some(&one), "luks", &v(&["cryptroot"]), &v(&["vda2"])), At::Layout(us.clone()));
        let null = kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}, "prompts": null}"#);
        assert_eq!(key_prompt(Some(&null), "luks", &v(&["x"]), &v(&[])), At::Layout(us.clone()));
        // A list that names it nowhere (review of open question 34: a
        // `noauto` container, a ZFS key read later): no start-up prompt
        // asks it, whatever boot_prompt says of the others.
        let listed = kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}, "prompts": []}"#);
        assert_eq!(key_prompt(Some(&listed), "luks", &v(&["x"]), &v(&[])), At::NotAtStart);
        assert_eq!(key_prompt(k, "luks", &v(&["x"]), &v(&[])), At::NotAtStart);
        assert_eq!(key_prompt(None, "luks", &v(&["x"]), &v(&[])), At::Unknown);
        // A layout that isn't an XKB name is unknown, never passed on.
        let bad = kb(r#"{"prompts": [{"kind": "luks", "name": "a", "xkb": {"layout": "de; reboot", "variant": null}}]}"#);
        assert_eq!(key_prompt(Some(&bad), "luks", &v(&["a"]), &v(&[])), At::Unknown);
    }
}
