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
    Layout {
        layout,
        variant,
        name,
    }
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
        Xkb {
            layout: l.layout.to_string(),
            variant: l.variant.map(str::to_string),
        }
    }

    /// The console's when it isn't known: a `loadkeys` that failed may
    /// have changed some of the keys.  No row of the table, so it is never
    /// offered, loaded or equal to one that is; its name reads as theirs.
    pub fn unknown() -> Xkb {
        Xkb {
            layout: "an unknown layout".to_string(),
            variant: None,
        }
    }

    /// The table's row, if it has one.
    pub fn row(&self) -> Option<&'static Layout> {
        LAYOUTS
            .iter()
            .find(|r| r.layout == self.layout && r.variant == self.variant.as_deref())
    }

    /// The table's row of the layout without its variant.
    fn base_row(&self) -> Option<&'static Layout> {
        LAYOUTS
            .iter()
            .find(|r| r.layout == self.layout && r.variant.is_none())
    }

    /// `German (de, nodeadkeys)`, `English (US)`, or the XKB names alone
    /// for a layout the table hasn't.
    pub fn name(&self) -> String {
        // autorewritten
        if *self == Xkb::of(&US) {
            return US.name.to_string();
        }
        let names = match &self.variant {
            Some(variant) => format!("{}, {variant}", self.layout),
            None => self.layout.clone(),
        };
        match self.base_row() {
            Some(base) => format!("{} ({names})", base.name),
            None => names,
        }
    }

    /// The base layout's name alone: `German`.
    pub fn short(&self) -> String {
        match self.base_row() {
            Some(base) => base.name.to_string(),
            None => self.layout.clone(),
        }
    }
}

fn xkb_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// The layout a machine's backup names (`keyboard.canonical`), when it
/// names one in XKB's form.
pub fn canonical(kb: Option<&Value>) -> Option<Xkb> {
    let c = kb?.get("canonical")?;
    let layout = c.get_str("layout").filter(|l| xkb_name(l))?.to_string();
    let variant = c
        .get_str("variant")
        .filter(|v| xkb_name(v))
        .map(str::to_string);
    Some(Xkb { layout, variant })
}

/// The layout the backup's repository password was typed on, as
/// `bko-backup setup` asked it (`keyboard.at_setup`, XKB names: BB7b);
/// else the machine's own (`canonical`).  `at_setup` `"ssh"` (typed over
/// SSH, on another computer's keyboard) or null names none of its own.
pub fn password(kb: Option<&Value>) -> Option<Xkb> {
    if let Some(a) = kb.and_then(|k| k.get("at_setup")) {
        if let Some(layout) = a.get_str("layout").filter(|l| xkb_name(l)) {
            let variant = a
                .get_str("variant")
                .filter(|v| xkb_name(v))
                .map(str::to_string);
            return Some(Xkb {
                layout: layout.to_string(),
                variant,
            });
        }
    }
    canonical(kb)
}

/// The other layouts its users' desktops had, in order (`desktop[].layouts`).
pub fn desktop(kb: Option<&Value>) -> Vec<Xkb> {
    let mut v: Vec<Xkb> = Vec::new();
    for d in kb.map(|k| k.arr_at(&["desktop"])).unwrap_or(&[]) {
        for x in d.arr_at(&["layouts"]) {
            if let Some(l) = x.get_str("layout").filter(|l| xkb_name(l)) {
                let k = Xkb {
                    layout: l.to_string(),
                    variant: x
                        .get_str("variant")
                        .filter(|v| xkb_name(v))
                        .map(str::to_string),
                };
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
/// layouts, holt-json.md's open question 34; every dump before RT10l), or
/// says US from too little (`guessed_us`).
/// `where` `system` (a container the running system opens) gives its
/// `xkb`, the console's map.
pub fn boot_prompt(kb: Option<&Value>) -> Option<Xkb> {
    let b = kb?.get("boot_prompt").filter(|b| !b.is_null())?;
    if b.get_str("where") == Some("initramfs") && kb.is_some_and(guessed_us) {
        return None;
    }
    if let Some(x) = b.get("xkb") {
        if let Some(layout) = x.get_str("layout").filter(|l| xkb_name(l)) {
            let variant = x
                .get_str("variant")
                .filter(|v| xkb_name(v))
                .map(str::to_string);
            return Some(Xkb {
                layout: layout.to_string(),
                variant,
            });
        }
    }
    if b.get_bool("us_fallback") == Some(true)
        || matches!(b.get_str("where"), Some("loader" | "boot"))
    {
        return Some(Xkb::of(&US));
    }
    if b.get("native").is_some_and(|n| !n.is_null()) {
        return canonical(kb);
    }
    None
}

/// Whether a US initramfs prompt in KB is one bko-holt gave Debian's
/// initramfs-tools from initramfs.conf's `KEYMAP` alone, as it did from
/// 2026-12-07 until QA 29: the packages' own files have the last word there,
/// and cryptsetup-initramfs's asks for the console's map.  So that prompt's
/// layout isn't known, unless the console's is US too.  With GRUB's prompt
/// before it, `why` is GRUB's, and any US there may be right: it isn't known
/// on a machine of Debian's family whose own layout is another.
fn guessed_us(kb: &Value) -> bool {
    const CONF: Option<&str> = Some("/etc/default/keyboard");
    let own = canonical(Some(kb));
    let us = Xkb::of(&US);
    match kb.str_at(&["boot_prompt", "builder"]) {
        Some("initramfs-tools") => {
            let guess = kb
                .str_at(&["boot_prompt", "why"])
                .and_then(|w| w.split_once("initramfs.conf KEYMAP="))
                .is_some_and(|(_, k)| !k.starts_with(['y', 'Y']));
            guess && !(own == Some(us) && kb.str_at(&["xkb", "source"]) == CONF)
        }
        Some("grub") => {
            kb.str_at(&["console", "source"]) == CONF && own.is_some_and(|own| own != us)
        }
        _ => false,
    }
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
/// question 34).  One entry whose layout isn't known (`guessed_us` too)
/// makes it unknown.
pub fn key_prompt(kb: Option<&Value>, kind: &str, names: &[String], devices: &[String]) -> At {
    let kind = if kind == "luks_kept_header" {
        "luks"
    } else {
        kind
    };
    let Some(listed) = kb.and_then(|k| k.get("prompts")).and_then(Value::as_array) else {
        return boot_prompt(kb).map_or(At::Unknown, At::Layout);
    };
    let mine: Vec<&Value> = listed
        .iter()
        .filter(|e| e.get_str("kind") == Some(kind))
        .filter(|e| {
            e.get_str("name")
                .is_some_and(|n| names.iter().any(|x| x == n))
                || e.get_str("device")
                    .is_some_and(|d| devices.iter().any(|x| x == d))
        })
        .collect();
    if mine.is_empty() {
        return At::NotAtStart;
    }
    let mut seen: Vec<Xkb> = Vec::new();
    for e in mine {
        let Some(layout) = e
            .get("xkb")
            .and_then(|x| x.get_str("layout"))
            .filter(|l| xkb_name(l))
        else {
            return At::Unknown;
        };
        let x = Xkb {
            layout: layout.to_string(),
            variant: e
                .get("xkb")
                .and_then(|x| x.get_str("variant"))
                .filter(|v| xkb_name(v))
                .map(str::to_string),
        };
        if e.get_str("where") == Some("initramfs")
            && x == Xkb::of(&US)
            && kb.is_some_and(guessed_us)
        {
            return At::Unknown;
        }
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

/// The main keys' first two levels (plain, Shift), for the layouts whose
/// keys this stick knows against US (holt-json.md's open question 47; the
/// same pairs as `strings::layout_moves`).  In US's key order: the number
/// row from the key left of 1 (13), the top row with the key above Enter
/// (13), the home row (11), the bottom row (10), space, then the key left
/// of the bottom row on ISO keyboards.  `\0`: no character counted there
/// (a dead key; or US's ISO key, whose `< >` are on other keys in de and
/// ch anyway).  Only where each character sits matters, and only against
/// US, so a character US can't type is always told; AltGr's level
/// isn't here, so a character only AltGr gives is told too.
type Keys = [&'static str; 2];
const KEYS_US: Keys = [
    "`1234567890-=qwertyuiop[]\\asdfghjkl;'zxcvbnm,./ \0",
    "~!@#$%^&*()_+QWERTYUIOP{}|ASDFGHJKL:\"ZXCVBNM<>? \0",
];
/// German and Austrian (XKB's `at` is `de`'s keys).
const KEYS_DE: Keys = [
    "\01234567890ß\0qwertzuiopü+#asdfghjklöäyxcvbnm,.- <",
    "°!\"§$%&/()=?\0QWERTZUIOPÜ*'ASDFGHJKLÖÄYXCVBNM;:_ >",
];
/// Swiss German and Swiss French (the same keys for every character US
/// has).
const KEYS_CH: Keys = [
    "§1234567890'\0qwertzuiopü\0$asdfghjklöäyxcvbnm,.- <",
    "°+\"*ç%&/()=?\0QWERTZUIOPè!£ASDFGHJKLéàYXCVBNM;:_ >",
];

/// The keys of a layout this stick knows against US: plain US, and the
/// variants of de, at and ch that move no key a US character is on.
fn keys_of(x: &Xkb) -> Option<&'static Keys> {
    let v = x.variant.as_deref();
    match x.layout.as_str() {
        "us" if v.is_none() => Some(&KEYS_US),
        "de" | "at"
            if matches!(
                v,
                None | Some("nodeadkeys" | "deadacute" | "deadgraveacute" | "sundeadkeys")
            ) =>
        {
            Some(&KEYS_DE)
        }
        "ch" if matches!(
            v,
            None | Some(
                "de_nodeadkeys" | "de_sundeadkeys" | "fr" | "fr_nodeadkeys" | "fr_sundeadkeys"
            )
        ) =>
        {
            Some(&KEYS_CH)
        }
        _ => None,
    }
}

/// Where C is on KEYS: each level and key that gives it.
fn spots(keys: &Keys, c: char) -> Vec<(usize, usize)> {
    let mut v = Vec::new();
    if c == '\0' {
        return v;
    }
    for (level, row) in keys.iter().enumerate() {
        v.extend(
            row.chars()
                .enumerate()
                .filter(|(_, k)| *k == c)
                .map(|(i, _)| (level, i)),
        );
    }
    v
}

/// What `moved_chars` found in a passphrase.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Moved {
    /// On other keys (or levels, or AltGr's) in the two layouts.
    pub moved: Vec<char>,
    /// US has no key for them: at a US prompt it can't be typed (review
    /// of open question 47).  Bytes that aren't UTF-8 are here as U+FFFD.
    pub untyped: Vec<char>,
    /// Some pair of THERE's layouts isn't one this stick knows, so there
    /// may be more (a layout whose keys it doesn't know, or no US among
    /// them).
    pub partial: bool,
}

impl Moved {
    pub fn is_empty(&self) -> bool {
        self.moved.is_empty() && self.untyped.is_empty()
    }
}

/// The characters of PASS whose keys differ between the start-up prompts'
/// layouts THERE (holt-json.md's open question 47): for each pair this
/// stick knows (US against de, at or ch), a character US has no key for,
/// else one on other keys in the two (or that the other gives only with
/// AltGr).  Each once, in Unicode's order, not the passphrase's, in one
/// list.  Empty when no pair is known or nothing moves.  Nothing of PASS
/// is kept but what is returned.
pub fn moved_chars(there: &[Xkb], pass: &[u8]) -> Moved {
    // US against each other layout this stick knows: the pairs it knows.
    // A character on the same keys as in US in each of them is on the same
    // keys in all, so with US there every pair of known layouts is told.
    let known: Vec<&Keys> = there.iter().filter_map(keys_of).collect();
    let has_us = known.iter().any(|k| *k == &KEYS_US);
    let pairs: Vec<&Keys> = if has_us {
        known.iter().copied().filter(|k| *k != &KEYS_US).collect()
    } else {
        Vec::new()
    };
    let partial = there.len() > 1 && (known.len() < there.len() || !has_us);
    let mut out = Moved {
        partial,
        ..Moved::default()
    };
    if pairs.is_empty() {
        return out;
    }
    let mut look = |c: char| {
        if out.moved.contains(&c) || out.untyped.contains(&c) {
            return;
        }
        let us = spots(&KEYS_US, c);
        if us.is_empty() {
            out.untyped.push(c);
        } else if pairs.iter().any(|k| spots(k, c) != us) {
            out.moved.push(c);
        }
    };
    for chunk in pass.utf8_chunks() {
        chunk.valid().chars().for_each(&mut look);
        if !chunk.invalid().is_empty() {
            look(char::REPLACEMENT_CHARACTER);
        }
    }
    out.moved.sort_unstable();
    out.untyped.sort_unstable();
    out
}

/// The keyboard as it is now.
#[derive(Clone, Debug)]
pub struct Keyboard {
    pub set: Xkb,
    pub from: From,
    /// What the console has: `set`, but while the Keyboard screen tries
    /// others, or a layout failed to load (`App::layout_back`).
    pub loaded: Xkb,
    /// This stick can change the layout here (a screen console, with the
    /// tools).
    pub can_change: bool,
    /// The machines (install IDs) the offer was made for: once each.
    pub offered: Vec<String>,
}

impl Keyboard {
    pub fn new(can_change: bool) -> Keyboard {
        Keyboard {
            set: Xkb::of(&US),
            from: From::Default,
            loaded: Xkb::of(&US),
            can_change,
            offered: Vec::new(),
        }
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
        let de = Xkb {
            layout: "de".into(),
            variant: Some("nodeadkeys".into()),
        };
        assert_eq!(de.name(), "German (de, nodeadkeys)");
        assert_eq!(de.short(), "German");
        assert_eq!(
            Xkb {
                layout: "xx".into(),
                variant: None
            }
            .name(),
            "xx"
        );
        let not_known = Xkb::unknown();
        assert_eq!(
            (not_known.name(), not_known.short(), not_known.row()),
            ("an unknown layout".into(), "an unknown layout".into(), None)
        );
        let kb = crate::json::parse(
            r#"{"canonical": {"layout": "de", "variant": "nodeadkeys", "from": "xkb"},
                "desktop": [{"source": "kxkbrc", "layouts": [{"layout": "de", "variant": "nodeadkeys"}, {"layout": "us", "variant": null}]}]}"#,
        )
        .unwrap();
        assert_eq!(canonical(Some(&kb)), Some(de.clone()));
        assert_eq!(desktop(Some(&kb)), vec![de, Xkb::of(&US)]);
        let bad =
            crate::json::parse(r#"{"canonical": {"layout": "de; rm -rf /", "variant": null}}"#)
                .unwrap();
        assert_eq!(canonical(Some(&bad)), None);
        assert_eq!(canonical(None), None);
        // The password's layout: setup's answer first, then the machine's.
        let at = crate::json::parse(
            r#"{"at_setup": {"layout": "fr", "variant": "bepo"}, "canonical": {"layout": "de", "variant": null}}"#,
        )
        .unwrap();
        assert_eq!(
            password(Some(&at)),
            Some(Xkb {
                layout: "fr".into(),
                variant: Some("bepo".into())
            })
        );
        let plain = crate::json::parse(r#"{"at_setup": {"layout": "fr", "variant": ""}}"#).unwrap();
        assert_eq!(
            password(Some(&plain)),
            Some(Xkb {
                layout: "fr".into(),
                variant: None
            })
        );
        for other in [r#""ssh""#, "null", r#"{"layout": "F R"}"#] {
            let k = crate::json::parse(&format!(
                r#"{{"at_setup": {other}, "canonical": {{"layout": "de"}}}}"#
            ))
            .unwrap();
            assert_eq!(
                password(Some(&k)),
                Some(Xkb {
                    layout: "de".into(),
                    variant: None
                }),
                "{other}"
            );
        }
        assert_eq!(password(None), None);
        assert!(
            LAYOUTS
                .iter()
                .all(|l| xkb_name(l.layout) && l.variant.is_none_or(xkb_name))
        );
        assert!(NATIVE.is_empty(), "open question 11 decides the table");
    }

    #[test]
    fn the_start_up_prompts_layout() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        let de = r#""canonical": {"layout": "de", "variant": null}"#;
        // Debian's initramfs without KEYMAP=y: US whatever the console has.
        assert_eq!(
            boot_prompt(Some(&kb(&format!(
                r#"{{{de}, "boot_prompt": {{"where": "initramfs", "us_fallback": true, "native": null}}}}"#
            )))),
            Some(Xkb::of(&US))
        );
        // FreeBSD's loader and OpenBSD's boot are US by nature.
        for w in ["loader", "boot"] {
            assert_eq!(
                boot_prompt(Some(&kb(&format!(
                    r#"{{{de}, "boot_prompt": {{"where": "{w}", "us_fallback": false, "native": null}}}}"#
                )))),
                Some(Xkb::of(&US))
            );
        }
        // A prompt that loads the console's map: the backup's layout.
        let native = kb(&format!(
            r#"{{{de}, "boot_prompt": {{"where": "initramfs", "us_fallback": false, "native": "de-latin1"}}}}"#
        ));
        assert_eq!(
            boot_prompt(Some(&native)),
            Some(Xkb {
                layout: "de".into(),
                variant: None
            })
        );
        // The dump doesn't say (every dump before RT10l): not known.
        assert_eq!(boot_prompt(Some(&kb(&format!("{{{de}}}")))), None);
        assert_eq!(
            boot_prompt(Some(&kb(&format!(r#"{{{de}, "boot_prompt": null}}"#)))),
            None
        );
        assert_eq!(
            boot_prompt(Some(&kb(
                r#"{"boot_prompt": {"where": "initramfs", "us_fallback": false, "native": null}}"#
            ))),
            None
        );
        assert_eq!(boot_prompt(None), None);
    }

    /// bko-holt's sections as RT10l writes them (holt/tests/fixtures/
    /// dump-sections-json): `boot_prompt.xkb` is the prompt's layout.
    #[test]
    fn the_start_up_prompt_as_bko_holt_writes_it() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        // Arch, mkinitcpio's keymap hook: the console's map at the prompt.
        let arch = kb(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "mkinitcpio", "native": "de-latin1-nodeadkeys", "us_fallback": false, "why": "mkinitcpio HOOKS has keymap", "xkb": {"layout": "de", "variant": "nodeadkeys"}},
                          "canonical": {"layout": "de", "variant": "nodeadkeys", "from": "console"}, "notes": []}"#,
        );
        assert_eq!(
            boot_prompt(Some(&arch)),
            Some(Xkb {
                layout: "de".into(),
                variant: Some("nodeadkeys".into())
            })
        );
        // Debian, initramfs-tools with KEYMAP=y: setupcon's map, no native name.
        let deb = kb(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": false, "why": "initramfs.conf KEYMAP=y", "xkb": {"layout": "fr", "variant": null}},
                         "canonical": {"layout": "fr", "variant": null, "from": "xkb"}}"#,
        );
        assert_eq!(
            boot_prompt(Some(&deb)),
            Some(Xkb {
                layout: "fr".into(),
                variant: None
            })
        );
        // Nothing asked at start-up, or a builder bko-holt doesn't know.
        let none = kb(
            r#"{"boot_prompt": {"where": "none", "builder": null, "native": null, "us_fallback": null, "why": "no encrypted container asks for a passphrase at start-up", "xkb": null}}"#,
        );
        assert_eq!(boot_prompt(Some(&none)), None);
        // Asked by the running system after start-up (review of RT10l): the
        // console's map.
        let sys = kb(
            r#"{"boot_prompt": {"where": "system", "builder": null, "native": null, "us_fallback": false, "why": "home_crypt: asked after start-up, with the console's map", "xkb": {"layout": "de", "variant": null}}}"#,
        );
        assert_eq!(
            boot_prompt(Some(&sys)),
            Some(Xkb {
                layout: "de".into(),
                variant: None
            })
        );
        // Two prompts in different layouts: no answer, so no offer.
        let two = kb(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": null, "why": "two start-up prompts in different layouts: initramfs us (...), then the running system de (...)", "xkb": null},
                         "canonical": {"layout": "de", "variant": null, "from": "xkb"}}"#,
        );
        assert_eq!(boot_prompt(Some(&two)), None);
        // A layout that isn't XKB's form is no answer.
        let bad = kb(
            r#"{"boot_prompt": {"where": "initramfs", "us_fallback": null, "native": null, "xkb": {"layout": "de; reboot", "variant": null}}}"#,
        );
        assert_eq!(boot_prompt(Some(&bad)), None);
    }

    /// Review of QA 29: dumps made before it give Debian's initramfs US from
    /// initramfs.conf alone: not known, at that prompt only.
    #[test]
    fn an_older_dumps_guess_isnt_known() {
        let v = |x: &str| vec![x.to_string()];
        let us = Xkb::of(&US);
        let de = Xkb {
            layout: "de".into(),
            variant: None,
        };
        // As a dump of Debian has it, its layout OWN, with its /home asked
        // for later.
        let kb = |builder: &str, why: &str, own: &str| {
            let (first, grub) = if builder == "grub" {
                (
                    "grub",
                    r#"{"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "grub", "xkb": {"layout": "us", "variant": null}}, "#,
                )
            } else {
                ("initramfs", "")
            };
            crate::json::parse(&format!(
                r#"{{"console": {{"source": "/etc/default/keyboard", "native": null, "cmdline": null}},
                    "boot_prompt": {{"where": "{first}", "builder": "{builder}", "native": null, "us_fallback": true, "why": "{why}", "xkb": {{"layout": "us", "variant": null}}}},
                    "prompts": [{grub}{{"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "initramfs", "xkb": {{"layout": "us", "variant": null}}}},
                                {{"kind": "luks", "name": "home_crypt", "device": "vdb1", "where": "system", "xkb": {{"layout": "{own}", "variant": null}}}}],
                    "xkb": {{"source": "/etc/default/keyboard", "model": "pc105", "layout": "{own}", "variant": null, "options": null}},
                    "canonical": {{"layout": "{own}", "variant": null, "from": "xkb"}}}}"#
            ))
            .unwrap()
        };
        let root = |k: &Value| key_prompt(Some(k), "luks", &v("cryptroot"), &v("vda2"));
        let home = |k: &Value| key_prompt(Some(k), "luks", &v("home_crypt"), &v("vdb1"));
        let (n, grub) = (
            "initramfs.conf KEYMAP=n (cryptroot)",
            "GRUB_ENABLE_CRYPTODISK=y (/boot is in a LUKS container), and grub.cfg loads no keymap",
        );
        let old = kb("initramfs-tools", n, "de");
        assert_eq!(
            (boot_prompt(Some(&old)), root(&old), home(&old)),
            (None, At::Unknown, At::Layout(de.clone()))
        );
        // The words it had with a prompt of another layout after it.
        let two = format!(
            "two start-up prompts in different layouts: initramfs us ({n}), then the running system de (home_crypt: asked after start-up, with the console's map)"
        );
        let old = kb("initramfs-tools", &two, "de");
        assert_eq!(
            (root(&old), home(&old)),
            (At::Unknown, At::Layout(de.clone()))
        );
        // GRUB's prompt first: GRUB's US is known, the initramfs's isn't.
        let old = kb("grub", grub, "de");
        assert_eq!(
            (boot_prompt(Some(&old)), root(&old), home(&old)),
            (Some(us.clone()), At::Unknown, At::Layout(de))
        );
        // X11 has a file of its own, which a dump gives for the machine's
        // layout: with GRUB's prompt, US stays unless that is another, or if
        // no file names one; the guess from initramfs.conf doesn't, as the
        // console's may be another (review of QA 29).
        let x11 = |builder: &str, why: &str, own: &str| {
            let k = kb(builder, why, own).compact();
            let (console, xkb) = k.split_once(r#""xkb":{"source""#).unwrap();
            let xkb = xkb.replacen(
                "/etc/default/keyboard",
                "/etc/X11/xorg.conf.d/00-keyboard.conf",
                1,
            );
            crate::json::parse(&format!(r#"{console}"xkb":{{"source"{xkb}"#)).unwrap()
        };
        assert_eq!(root(&x11("grub", grub, "us")), At::Layout(us.clone()));
        assert_eq!(root(&kb("grub", grub, "")), At::Layout(us.clone()));
        assert_eq!(root(&x11("grub", grub, "de")), At::Unknown);
        assert_eq!(root(&x11("initramfs-tools", n, "us")), At::Unknown);
        // On a US machine it is US either way.  And what bko-holt says since,
        // or had right before.
        for (builder, why, own) in [
            ("initramfs-tools", n, "us"),
            ("grub", grub, "us"),
            (
                "initramfs-tools",
                "conf-hooks.d/cryptsetup KEYMAP=y, but console-setup isn't installed (cryptroot)",
                "de",
            ),
            (
                "initramfs-tools",
                "initramfs.conf KEYMAP=yes (cryptroot)",
                "de",
            ),
            (
                "mkinitcpio",
                "mkinitcpio HOOKS has neither keymap nor sd-vconsole (cryptroot)",
                "de",
            ),
        ] {
            let k = kb(builder, why, own);
            assert_eq!(
                (boot_prompt(Some(&k)), root(&k)),
                (Some(us.clone()), At::Layout(us.clone())),
                "{why}"
            );
        }
    }

    /// Open question 47: the characters on other keys at two prompts.
    #[test]
    fn the_characters_that_move() {
        let x = |l: &str, v: Option<&str>| Xkb {
            layout: l.into(),
            variant: v.map(str::to_string),
        };
        let us = Xkb::of(&US);
        let de = x("de", None);
        for k in [&KEYS_US, &KEYS_DE, &KEYS_CH] {
            assert!(
                k.iter().all(|r| r.chars().count() == 49),
                "49 keys a level: {k:?}"
            );
        }
        let m =
            |there: &[Xkb], p: &[u8]| moved_chars(there, p).moved.into_iter().collect::<String>();
        let u = |there: &[Xkb], p: &[u8]| {
            moved_chars(there, p)
                .untyped
                .into_iter()
                .collect::<String>()
        };
        // Letters but Y and Z, digits, space, comma and full stop stay;
        // so do ! $ and % against German.
        let same = b"abcdefghijklmnopqrstuvwxABCDEFGHIJKLMNOPQRSTUVWX0123456789 ,.!$%";
        assert!(moved_chars(&[us.clone(), de.clone()], same).is_empty());
        assert_eq!(
            moved_chars(&[de.clone(), us.clone()], b"Zebra@home"),
            Moved {
                moved: vec!['@', 'Z'],
                untyped: vec![],
                partial: false
            }
        );
        let all_us: Vec<u8> = (0x21u8..0x7f).collect();
        assert_eq!(
            m(&[us.clone(), de.clone()], &all_us),
            "\"#&'()*+-/:;<=>?@YZ[\\]^_`yz{|}~"
        );
        assert_eq!(u(&[us.clone(), de.clone()], &all_us), "");
        // Swiss German moves ! and $ too; Austrian is German's.
        assert_eq!(m(&[us.clone(), x("ch", None)], b"!$%yz"), "!$yz");
        assert_eq!(m(&[us.clone(), x("at", Some("nodeadkeys"))], b"!y"), "y");
        // Characters US has no key for, and bytes that aren't text: apart
        // from those only on other keys (review of open question 47).
        let g = moved_chars(
            &[us.clone(), de.clone()],
            "Gr\u{fc}\u{df}e y\u{20ac}".as_bytes(),
        );
        assert_eq!(
            (g.moved, g.untyped),
            (vec!['y'], vec!['\u{df}', '\u{fc}', '\u{20ac}'])
        );
        assert_eq!(u(&[us.clone(), de.clone()], b"a\xffb"), "\u{fffd}");
        // Each once, in Unicode's order.
        assert_eq!(m(&[us.clone(), de.clone()], b"zzyZ"), "Zyz");
        // Pairs this stick doesn't know: nothing said.
        for there in [
            vec![us.clone(), x("fr", None)],
            vec![us.clone(), x("de", Some("neo"))],
            vec![x("us", Some("intl")), de.clone()],
            vec![de.clone(), x("ch", None)],
        ] {
            let w = moved_chars(&there, b"azerty\xc3\xa4");
            assert!(w.is_empty() && w.partial, "{there:?}: {w:?}");
        }
        assert_eq!(moved_chars(&[us.clone()], b"yz"), Moved::default());
        // Three prompts: each known pair with US, and told that there may
        // be more.
        let three = moved_chars(&[us.clone(), x("fr", None), de.clone()], b"ya");
        assert_eq!((three.moved, three.partial), (vec!['y'], true));
        // Each known layout against US tells every pair of them.
        let known = moved_chars(&[us.clone(), de.clone(), x("ch", None)], b"y$");
        assert_eq!((known.moved, known.partial), (vec!['$', 'y'], false));
        // The same pairs as the start-up keyboard's screen names.
        for l in LAYOUTS.iter().filter(|l| l.layout != "us") {
            assert_eq!(
                keys_of(&Xkb::of(l)).is_some(),
                crate::app::strings::layout_moves(l.layout).is_some(),
                "{l:?}"
            );
        }
    }

    /// Open question 34: each key's layout from `prompts`.
    #[test]
    fn each_key_from_the_prompts() {
        let kb = |t: &str| crate::json::parse(t).unwrap();
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<String>>();
        let us = Xkb::of(&US);
        let de = Xkb {
            layout: "de".into(),
            variant: None,
        };
        let two = kb(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": null, "why": "two start-up prompts in different layouts", "xkb": null},
            "prompts": [{"kind": "luks", "name": "cryptroot", "uuid": null, "device": "vda2", "where": "initramfs", "xkb": {"layout": "us", "variant": null}},
                        {"kind": "luks", "name": "home_crypt", "uuid": null, "device": "vdb1", "where": "system", "xkb": {"layout": "de", "variant": null}},
                        {"kind": "zfs", "name": "tank/secret", "uuid": null, "device": null, "where": "system", "xkb": null}]}"#,
        );
        let k = Some(&two);
        // By name, by device; a kept header's is luks.
        assert_eq!(
            key_prompt(k, "luks", &v(&["cryptroot"]), &v(&[])),
            At::Layout(us.clone())
        );
        assert_eq!(
            key_prompt(k, "luks_kept_header", &v(&["x"]), &v(&["vdb1"])),
            At::Layout(de.clone())
        );
        // One group of both: they differ, in the prompts' order.
        assert_eq!(
            key_prompt(
                k,
                "luks",
                &v(&["cryptroot", "home_crypt"]),
                &v(&["vda2", "vdb1"])
            ),
            At::Differ(vec![us.clone(), de.clone()])
        );
        // Another kind's entry of that name isn't it: no prompt asks a
        // GELI key here.  An unknown layout is unknown.
        assert_eq!(
            key_prompt(k, "geli", &v(&["cryptroot"]), &v(&["vda2"])),
            At::NotAtStart
        );
        assert_eq!(
            key_prompt(k, "zfs", &v(&["tank/secret"]), &v(&[])),
            At::Unknown
        );
        // No `prompts` (a dump before it), or null (not known):
        // boot_prompt's.
        let one =
            kb(r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}}"#);
        assert_eq!(
            key_prompt(Some(&one), "luks", &v(&["cryptroot"]), &v(&["vda2"])),
            At::Layout(us.clone())
        );
        let null = kb(
            r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}, "prompts": null}"#,
        );
        assert_eq!(
            key_prompt(Some(&null), "luks", &v(&["x"]), &v(&[])),
            At::Layout(us.clone())
        );
        // A list that names it nowhere (review of open question 34: a
        // `noauto` container, a ZFS key read later): no start-up prompt
        // asks it, whatever boot_prompt says of the others.
        let listed = kb(
            r#"{"boot_prompt": {"where": "initramfs", "us_fallback": true, "native": null}, "prompts": []}"#,
        );
        assert_eq!(
            key_prompt(Some(&listed), "luks", &v(&["x"]), &v(&[])),
            At::NotAtStart
        );
        assert_eq!(key_prompt(k, "luks", &v(&["x"]), &v(&[])), At::NotAtStart);
        assert_eq!(key_prompt(None, "luks", &v(&["x"]), &v(&[])), At::Unknown);
        // A layout that isn't an XKB name is unknown, never passed on.
        let bad = kb(
            r#"{"prompts": [{"kind": "luks", "name": "a", "xkb": {"layout": "de; reboot", "variant": null}}]}"#,
        );
        assert_eq!(
            key_prompt(Some(&bad), "luks", &v(&["a"]), &v(&[])),
            At::Unknown
        );
    }
}
