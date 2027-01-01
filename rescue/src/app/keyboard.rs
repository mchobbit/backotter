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

/// Whether S has the form of an XKB name: a backup's text ends up on the
/// screen and in `ckbcomp`'s arguments, so nothing else is taken from it.
fn xkb_name(s: &str) -> bool {
    matches!(s.len(), 1..=32)
        && s.bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// The `layout` and `variant` of V.  None without a good layout; a bad
/// variant is dropped, and the layout stands without one.
fn xkb_from(v: &Value) -> Option<Xkb> {
    let name = |key| v.get_str(key).filter(|s| xkb_name(s)).map(str::to_string);
    Some(Xkb {
        layout: name("layout")?,
        variant: name("variant"),
    })
}

/// The layout a machine's backup names (`keyboard.canonical`), when it
/// names one in XKB's form.
pub fn canonical(kb: Option<&Value>) -> Option<Xkb> {
    kb?.get("canonical").and_then(xkb_from)
}

/// The layout the backup's repository password was typed on, as
/// `bko-backup setup` asked it (`keyboard.at_setup`, XKB names: BB7b);
/// else the machine's own (`canonical`).  `at_setup` `"ssh"` (typed over
/// SSH, on another computer's keyboard) or null names none of its own.
pub fn password(kb: Option<&Value>) -> Option<Xkb> {
    let at_setup = kb?.get("at_setup").and_then(xkb_from);
    at_setup.or_else(|| canonical(kb))
}

/// The layouts its users' desktops had, each once, in order
/// (`desktop[].layouts`).
pub fn desktop(kb: Option<&Value>) -> Vec<Xkb> {
    // autorewritten
    let desktops = kb.map_or(&[][..], |k| k.arr_at(&["desktop"]));
    let mut found = Vec::new();
    for d in desktops {
        for x in d.arr_at(&["layouts"]).iter().filter_map(xkb_from) {
            if !found.contains(&x) {
                found.push(x);
            }
        }
    }
    found
}

/// The layout the machine's start-up prompt takes the disk passphrase in
/// (`keyboard.boot_prompt`, RT10l; rescue-screens.md, "The keyboard at
/// start-up").  The first of these that applies:
/// - None where the dump says US from too little (`guessed_us`);
/// - the dump's own answer in XKB's names (`xkb`).  `where` `system` (a
///   container the running system opens) gives the console's map there;
/// - US where no map is loaded (`us_fallback`, and FreeBSD's loader and
///   OpenBSD's boot, which are US by nature);
/// - the console's own layout where the prompt loads one (`native` named);
/// - None: the dump doesn't say (`where` `none`: nothing is asked at
///   start-up; a builder bko-holt doesn't know; two prompts in different
///   layouts, holt-json.md's open question 34; every dump before RT10l).
pub fn boot_prompt(kb: Option<&Value>) -> Option<Xkb> {
    // autorewritten
    let kb = kb?;
    let prompt = kb.get("boot_prompt")?;
    let place = prompt.get_str("where");
    if place == Some("initramfs") && guessed_us(kb) {
        return None;
    }
    if let Some(told) = prompt.get("xkb").and_then(xkb_from) {
        return Some(told);
    }
    if prompt.get_bool("us_fallback") == Some(true) || matches!(place, Some("loader" | "boot")) {
        return Some(Xkb::of(&US));
    }
    let loads_a_map = prompt.get("native").is_some_and(|n| !n.is_null());
    if loads_a_map {
        canonical(Some(kb))
    } else {
        None
    }
}

/// Whether a US initramfs prompt in KB is one bko-holt gave Debian's
/// initramfs-tools from initramfs.conf's `KEYMAP` alone, as it did from
/// 2026-12-07 until QA 29: the packages' own files have the last word there,
/// and cryptsetup-initramfs's asks for the console's map.  So that prompt's
/// layout isn't known, unless the console's is US too.  With GRUB's prompt
/// before it, `why` is GRUB's, and any US there may be right: it isn't known
/// on a machine of Debian's family whose own layout is another.
fn guessed_us(kb: &Value) -> bool {
    // autorewritten
    // The file Debian's family sets the console's layout in.
    let from_debians_file =
        |section| kb.str_at(&[section, "source"]) == Some("/etc/default/keyboard");
    let own_is_us = canonical(Some(kb)).map(|own| own == Xkb::of(&US));
    match kb.str_at(&["boot_prompt", "builder"]) {
        Some("initramfs-tools") => {
            let from_conf_alone = kb
                .str_at(&["boot_prompt", "why"])
                .and_then(|why| why.split_once("initramfs.conf KEYMAP="))
                .is_some_and(|(_, keymap)| !keymap.starts_with(['y', 'Y']));
            let console_is_us = own_is_us == Some(true) && from_debians_file("xkb");
            from_conf_alone && !console_is_us
        }
        Some("grub") => own_is_us == Some(false) && from_debians_file("console"),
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
/// not known) gives `boot_prompt`'s one answer.  A list that names none of
/// them says no start-up prompt asks it (review of open question 34).  One
/// entry whose layout isn't known (`guessed_us` too) makes it unknown.
pub fn key_prompt(kb: Option<&Value>, kind: &str, names: &[String], devices: &[String]) -> At {
    // autorewritten
    let Some(prompts) = kb.and_then(|k| k.get("prompts")?.as_array()) else {
        return boot_prompt(kb).map_or(At::Unknown, At::Layout);
    };
    let kind = match kind {
        "luks_kept_header" => "luks",
        other => other,
    };
    let is_one_of =
        |s: Option<&str>, list: &[String]| s.is_some_and(|s| list.iter().any(|x| x == s));
    let asks_it = |p: &&Value| {
        p.get_str("kind") == Some(kind)
            && (is_one_of(p.get_str("name"), names) || is_one_of(p.get_str("device"), devices))
    };

    let mut layouts = Vec::new();
    for prompt in prompts.iter().filter(asks_it) {
        let Some(x) = prompt.get("xkb").and_then(xkb_from) else {
            return At::Unknown;
        };
        let us_in_initramfs = prompt.get_str("where") == Some("initramfs") && x == Xkb::of(&US);
        if us_in_initramfs && kb.is_some_and(guessed_us) {
            return At::Unknown;
        }
        if !layouts.contains(&x) {
            layouts.push(x);
        }
    }
    match layouts.len() {
        0 => At::NotAtStart,
        1 => At::Layout(layouts.remove(0)),
        _ => At::Differ(layouts),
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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

/// Where the layout set now came from, for the keyboard line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum From {
    Default,
    Backup(String),
    Chosen,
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
    let mut args = vec!["-layout".to_string(), x.layout.clone()];
    if let Some(variant) = &x.variant {
        args.extend(["-variant".to_string(), variant.clone()]);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(layout: &str) -> Xkb {
        Xkb {
            layout: layout.to_string(),
            variant: None,
        }
    }

    fn with(layout: &str, variant: &str) -> Xkb {
        Xkb {
            layout: layout.to_string(),
            variant: Some(variant.to_string()),
        }
    }

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
    }

    fn list(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|s| s.to_string()).collect()
    }

    // The layouts and their names.

    #[test]
    fn a_layouts_names() {
        // autorewritten
        // The base layout's name, never the variant's own row's.
        for (xkb, name, short) in [
            (plain("us"), "English (US)", "English (US)"),
            (
                with("us", "intl"),
                "English (US) (us, intl)",
                "English (US)",
            ),
            (plain("de"), "German (de)", "German"),
            (
                with("de", "nodeadkeys"),
                "German (de, nodeadkeys)",
                "German",
            ),
            (with("ch", "fr"), "Swiss German (ch, fr)", "Swiss German"),
            (plain("xx"), "xx", "xx"),
            (with("xx", "neo"), "xx, neo", "xx"),
            // An empty variant is one too.
            (with("de", ""), "German (de, )", "German"),
        ] {
            assert_eq!((xkb.name(), xkb.short()), (name.into(), short.into()));
        }
        let unknown = Xkb::unknown();
        assert_eq!(unknown.name(), "an unknown layout");
        assert_eq!(unknown.short(), "an unknown layout");
    }

    #[test]
    fn the_layouts_listed() {
        // autorewritten
        let xkb = |l: &Layout| match l.variant {
            Some(variant) => format!("{}+{variant}", l.layout),
            None => l.layout.to_string(),
        };
        // The Keyboard screen shows them in this order.
        assert_eq!(
            LAYOUTS.iter().map(xkb).collect::<Vec<_>>().join(" "),
            "us de+nodeadkeys de gb fr be es it ch ch+fr pt br nl se no dk fi pl cz hu ru \
             us+intl us+dvorak ca latam tr"
        );
        for l in LAYOUTS {
            assert!(
                xkb_name(l.layout) && l.variant.is_none_or(xkb_name),
                "{l:?}"
            );
            assert_eq!(Xkb::of(l).row(), Some(l));
        }
        for not_listed in [
            plain("xx"),
            with("de", "neo"),
            with("de", ""),
            Xkb::unknown(),
        ] {
            assert_eq!(not_listed.row(), None);
        }
        assert!(NATIVE.is_empty(), "open question 11 decides the table");
    }

    // The layouts a backup names.

    #[test]
    fn the_form_of_an_xkb_name() {
        for good in ["us", "latam", "de_nodeadkeys", "az_-09", &"a".repeat(32)] {
            assert!(xkb_name(good), "{good}");
        }
        for bad in ["", "DE", " de", "de ", "de; rm -rf /", "é", &"a".repeat(33)] {
            assert!(!xkb_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_machines_own_layout() {
        // autorewritten
        for (own, layout) in [
            (
                r#"{"layout": "de", "variant": "nodeadkeys", "from": "xkb"}"#,
                Some(with("de", "nodeadkeys")),
            ),
            (r#"{"layout": "de"}"#, Some(plain("de"))),
            (r#"{"layout": "de", "variant": null}"#, Some(plain("de"))),
            // A variant that isn't XKB's form is dropped, a layout is no answer.
            (r#"{"layout": "de", "variant": ""}"#, Some(plain("de"))),
            (r#"{"layout": "de", "variant": "N O"}"#, Some(plain("de"))),
            (r#"{"layout": "de; rm -rf /", "variant": null}"#, None),
            (r#"{"variant": "nodeadkeys"}"#, None),
            (r#""de""#, None),
            ("null", None),
        ] {
            let kb = json(&format!(r#"{{"canonical": {own}}}"#));
            assert_eq!(canonical(Some(&kb)), layout, "{own}");
        }
        assert_eq!(canonical(Some(&json("{}"))), None);
        assert_eq!(canonical(None), None);
    }

    /// Setup's answer first, whole; then the machine's own.
    #[test]
    fn the_passwords_layout() {
        // autorewritten
        let own = with("de", "nodeadkeys");
        for (at_setup, layout) in [
            (r#"{"layout": "fr", "variant": "bepo"}"#, with("fr", "bepo")),
            (r#"{"layout": "fr", "variant": ""}"#, plain("fr")),
            (r#"{"layout": "fr"}"#, plain("fr")),
            (r#"{"layout": "F R", "variant": "bepo"}"#, own.clone()),
            (r#""ssh""#, own.clone()),
            ("null", own.clone()),
        ] {
            let kb = json(&format!(
                r#"{{"at_setup": {at_setup},
                    "canonical": {{"layout": "de", "variant": "nodeadkeys"}}}}"#
            ));
            assert_eq!(password(Some(&kb)), Some(layout), "{at_setup}");
        }
        let no_own = json(r#"{"at_setup": {"layout": "fr"}}"#);
        assert_eq!(password(Some(&no_own)), Some(plain("fr")));
        let no_answer = json(r#"{"canonical": {"layout": "de"}}"#);
        assert_eq!(password(Some(&no_answer)), Some(plain("de")));
        assert_eq!(password(None), None);
    }

    #[test]
    fn the_desktops_layouts() {
        // autorewritten
        // In order, each once; what can't be read is passed over.
        let kb = json(
            r#"{"desktop": [
                {"source": "kxkbrc", "layouts": [{"layout": "de", "variant": "nodeadkeys"},
                                                 {"layout": "us", "variant": null}]},
                null,
                {"layouts": "fr"},
                {"layouts": [{"layout": "F R"}, 3, {"layout": "us", "variant": "B A D"},
                             {"layout": "de"}, {"layout": "de", "variant": "nodeadkeys"}]}]}"#,
        );
        assert_eq!(
            desktop(Some(&kb)),
            [with("de", "nodeadkeys"), plain("us"), plain("de")]
        );
        for none in ["{}", r#"{"desktop": null}"#, r#"{"desktop": "de"}"#] {
            assert_eq!(desktop(Some(&json(none))), [], "{none}");
        }
        assert_eq!(desktop(None), []);
    }

    // The start-up prompts.

    /// `boot_prompt` of a machine whose own layout is German.
    fn prompt_on_german(boot_prompt_is: &str) -> Option<Xkb> {
        boot_prompt(Some(&json(&format!(
            r#"{{"canonical": {{"layout": "de", "variant": null}}, "boot_prompt": {boot_prompt_is}}}"#
        ))))
    }

    #[test]
    fn the_start_up_prompts_layout() {
        // autorewritten
        for (prompt, layout) in [
            // Debian's initramfs without KEYMAP=y: US whatever the console has.
            (
                r#"{"where": "initramfs", "us_fallback": true, "native": null}"#,
                Some("us"),
            ),
            // FreeBSD's loader and OpenBSD's boot are US by nature.
            (
                r#"{"where": "loader", "us_fallback": false, "native": null}"#,
                Some("us"),
            ),
            (
                r#"{"where": "boot", "us_fallback": false, "native": null}"#,
                Some("us"),
            ),
            // A prompt that loads the console's map: the backup's layout.
            (
                r#"{"where": "initramfs", "us_fallback": false, "native": "fr-latin1"}"#,
                Some("de"),
            ),
            // `xkb` goes before `us_fallback` and `loader`, those before `native`.
            (
                r#"{"where": "loader", "us_fallback": true, "native": "x", "xkb": {"layout": "fr"}}"#,
                Some("fr"),
            ),
            (
                r#"{"us_fallback": true, "native": "de-latin1"}"#,
                Some("us"),
            ),
            (r#"{"where": "loader", "native": "de-latin1"}"#, Some("us")),
            // A layout that isn't XKB's form is no answer: the rest is asked.
            (
                r#"{"us_fallback": true, "xkb": {"layout": "de; reboot"}}"#,
                Some("us"),
            ),
            (
                r#"{"where": "initramfs", "us_fallback": null, "native": null,
                    "xkb": {"layout": "de; reboot", "variant": null}}"#,
                None,
            ),
            // The dump doesn't say.
            (
                r#"{"where": "initramfs", "us_fallback": false, "native": null}"#,
                None,
            ),
            (r#"{"us_fallback": "true"}"#, None),
            (r#""us""#, None),
            ("null", None),
        ] {
            assert_eq!(prompt_on_german(prompt), layout.map(plain), "{prompt}");
        }
        // Every dump before RT10l.
        let before = json(r#"{"canonical": {"layout": "de", "variant": null}}"#);
        assert_eq!(boot_prompt(Some(&before)), None);
        // The console's own, but the backup doesn't name it.
        let unnamed = json(r#"{"boot_prompt": {"native": "de-latin1"}}"#);
        assert_eq!(boot_prompt(Some(&unnamed)), None);
        assert_eq!(boot_prompt(None), None);
    }

    /// bko-holt's sections as RT10l writes them (holt/tests/fixtures/
    /// dump-sections-json): `boot_prompt.xkb` is the prompt's layout.
    #[test]
    fn the_start_up_prompt_as_bko_holt_writes_it() {
        // autorewritten
        for (prompt, layout) in [
            // Arch, mkinitcpio's keymap hook: the console's map at the prompt.
            (
                r#"{"where": "initramfs", "builder": "mkinitcpio", "native": "de-latin1-nodeadkeys",
                    "us_fallback": false, "why": "mkinitcpio HOOKS has keymap",
                    "xkb": {"layout": "de", "variant": "nodeadkeys"}}"#,
                Some(with("de", "nodeadkeys")),
            ),
            // Debian, initramfs-tools with KEYMAP=y: setupcon's map, no native name.
            (
                r#"{"where": "initramfs", "builder": "initramfs-tools", "native": null,
                    "us_fallback": false, "why": "initramfs.conf KEYMAP=y",
                    "xkb": {"layout": "fr", "variant": null}}"#,
                Some(plain("fr")),
            ),
            // Nothing asked at start-up, or a builder bko-holt doesn't know.
            (
                r#"{"where": "none", "builder": null, "native": null, "us_fallback": null,
                    "why": "no encrypted container asks for a passphrase at start-up", "xkb": null}"#,
                None,
            ),
            // Asked by the running system after start-up (review of RT10l):
            // the console's map.
            (
                r#"{"where": "system", "builder": null, "native": null, "us_fallback": false,
                    "why": "home_crypt: asked after start-up, with the console's map",
                    "xkb": {"layout": "es", "variant": null}}"#,
                Some(plain("es")),
            ),
            // Two prompts in different layouts: no answer, so no offer.
            (
                r#"{"where": "initramfs", "builder": "initramfs-tools", "native": null, "us_fallback": null,
                    "why": "two start-up prompts in different layouts: initramfs us (...), then the running system de (...)",
                    "xkb": null}"#,
                None,
            ),
        ] {
            assert_eq!(prompt_on_german(prompt), layout, "{prompt}");
        }
    }

    const DEBIANS_FILE: &str = "/etc/default/keyboard";
    const CONF_N: &str = "initramfs.conf KEYMAP=n (cryptroot)";
    const GRUBS_WHY: &str =
        "GRUB_ENABLE_CRYPTODISK=y (/boot is in a LUKS container), and grub.cfg loads no keymap";

    /// The section of a Debian whose layout is OWN: the root's prompt is US
    /// in the initramfs (after GRUB's, if that is the BUILDER), and /home is
    /// asked for later, in OWN.  X11_FILE is where X11's layout is from.
    fn debian(builder: &str, why: &str, own: &Xkb, x11_file: &str) -> Value {
        // autorewritten
        let (first, grub) = if builder == "grub" {
            (
                "grub",
                r#"{"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "grub",
                    "xkb": {"layout": "us", "variant": null}},"#,
            )
        } else {
            ("initramfs", "")
        };
        let variant = own.variant.as_deref().unwrap_or("");
        let own = format!(r#""layout": "{}", "variant": "{variant}""#, own.layout);
        json(&format!(
            r#"{{"console": {{"source": "{DEBIANS_FILE}", "native": null, "cmdline": null}},
                "boot_prompt": {{"where": "{first}", "builder": "{builder}", "native": null,
                                 "us_fallback": true, "why": "{why}",
                                 "xkb": {{"layout": "us", "variant": null}}}},
                "prompts": [{grub}
                            {{"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "initramfs",
                              "xkb": {{"layout": "us", "variant": null}}}},
                            {{"kind": "luks", "name": "home_crypt", "device": "vdb1", "where": "system",
                              "xkb": {{{own}}}}}],
                "xkb": {{"source": "{x11_file}", "model": "pc105", {own}, "options": null}},
                "canonical": {{{own}, "from": "xkb"}}}}"#
        ))
    }

    fn root(kb: &Value) -> At {
        key_prompt(Some(kb), "luks", &list(&["cryptroot"]), &list(&["vda2"]))
    }

    fn home(kb: &Value) -> At {
        key_prompt(Some(kb), "luks", &list(&["home_crypt"]), &list(&["vdb1"]))
    }

    /// Review of QA 29: dumps made before it give Debian's initramfs US from
    /// initramfs.conf alone: not known, at that prompt only.
    #[test]
    fn an_older_dumps_guess_isnt_known() {
        // autorewritten
        // The words it had with a prompt of another layout after it.
        let two = format!(
            "two start-up prompts in different layouts: initramfs us ({CONF_N}), then the running \
             system de (home_crypt: asked after start-up, with the console's map)"
        );
        for why in [
            CONF_N,
            &two,
            "initramfs.conf KEYMAP=",
            "initramfs.conf KEYMAP= y",
            "initramfs.conf KEYMAP=n, then initramfs.conf KEYMAP=y",
        ] {
            for own in [plain("de"), with("us", "intl")] {
                let kb = debian("initramfs-tools", why, &own, DEBIANS_FILE);
                assert_eq!(
                    (boot_prompt(Some(&kb)), root(&kb), home(&kb)),
                    (None, At::Unknown, At::Layout(own)),
                    "{why}"
                );
            }
        }
        // GRUB's prompt first: GRUB's US is known, the initramfs's isn't.
        for own in [plain("de"), with("us", "intl")] {
            let kb = debian("grub", GRUBS_WHY, &own, DEBIANS_FILE);
            assert_eq!(
                (boot_prompt(Some(&kb)), root(&kb), home(&kb)),
                (Some(plain("us")), At::Unknown, At::Layout(own))
            );
        }
    }

    /// On a US machine it is US either way.  And what bko-holt says since QA
    /// 29, or had right before.
    #[test]
    fn a_us_prompt_that_is_no_guess() {
        // autorewritten
        for (builder, why, own) in [
            ("initramfs-tools", CONF_N, "us"),
            ("grub", GRUBS_WHY, "us"),
            // No file names the machine's layout.
            ("grub", GRUBS_WHY, ""),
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
                "initramfs-tools",
                "initramfs.conf KEYMAP=Y (cryptroot)",
                "de",
            ),
            (
                "initramfs-tools",
                "initramfs.conf KEYMAP=y, then initramfs.conf KEYMAP=n",
                "de",
            ),
            (
                "mkinitcpio",
                "mkinitcpio HOOKS has neither keymap nor sd-vconsole (cryptroot)",
                "de",
            ),
            ("mkinitcpio", CONF_N, "de"),
        ] {
            let kb = debian(builder, why, &plain(own), DEBIANS_FILE);
            assert_eq!(
                (boot_prompt(Some(&kb)), root(&kb)),
                (Some(plain("us")), At::Layout(plain("us"))),
                "{builder}, {why}, {own}"
            );
        }
    }

    /// X11 may have a file of its own, which a dump gives for the machine's
    /// layout: with GRUB's prompt, US stays unless that is another; the guess
    /// from initramfs.conf doesn't, as the console's may be another (review
    /// of QA 29).
    #[test]
    fn a_guess_when_x11_has_its_own_file() {
        // autorewritten
        for (builder, why, own, at_root) in [
            ("grub", GRUBS_WHY, "us", At::Layout(plain("us"))),
            ("grub", GRUBS_WHY, "de", At::Unknown),
            ("initramfs-tools", CONF_N, "us", At::Unknown),
        ] {
            let x11_file = "/etc/X11/xorg.conf.d/00-keyboard.conf";
            let kb = debian(builder, why, &plain(own), x11_file);
            assert_eq!(root(&kb), at_root, "{builder}, {own}");
            assert_eq!(home(&kb), At::Layout(plain(own)), "{builder}, {own}");
        }
    }

    /// Beside a guess: `boot_prompt` has no answer even if its `xkb` isn't
    /// US, but one of `prompts` that isn't US is no guess.  And GRUB on a
    /// machine that isn't of Debian's family.
    #[test]
    fn what_a_guess_reaches() {
        // autorewritten
        let kb = json(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools",
                                "why": "initramfs.conf KEYMAP=n", "xkb": {"layout": "de"}},
                "prompts": [{"kind": "luks", "name": "a", "where": "initramfs", "xkb": {"layout": "de"}}]}"#,
        );
        assert_eq!(boot_prompt(Some(&kb)), None);
        assert_eq!(
            key_prompt(Some(&kb), "luks", &list(&["a"]), &[]),
            At::Layout(plain("de"))
        );
        let arch = json(
            r#"{"console": {"source": "/etc/vconsole.conf"}, "xkb": {"source": "/etc/default/keyboard"},
                "canonical": {"layout": "de"}, "boot_prompt": {"where": "grub", "builder": "grub"},
                "prompts": [{"kind": "luks", "name": "cryptroot", "where": "initramfs", "xkb": {"layout": "us"}}]}"#,
        );
        assert_eq!(root(&arch), At::Layout(plain("us")));
    }

    /// Open question 34: each key's layout from `prompts`.
    #[test]
    fn each_key_from_the_prompts() {
        // autorewritten
        let kb = json(
            r#"{"boot_prompt": {"where": "initramfs", "builder": "initramfs-tools", "native": null,
                                "us_fallback": true, "why": "", "xkb": null},
                "prompts": [
                {"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "initramfs",
                 "xkb": {"layout": "us", "variant": null}},
                "not a prompt",
                {"name": "home_crypt", "device": "vdb1", "xkb": {"layout": "fr"}},
                {"kind": "luks", "name": "home_crypt", "device": "vdb1", "where": "system",
                 "xkb": {"layout": "de", "variant": null}},
                {"kind": "luks", "name": "cryptroot", "device": "vda2", "where": "system",
                 "xkb": {"layout": "us", "variant": "N O"}},
                {"kind": "luks", "name": "bad", "device": "vdc1", "where": "system",
                 "xkb": {"layout": "de; reboot", "variant": null}},
                {"kind": "luks_kept_header", "name": "kept", "xkb": {"layout": "de"}},
                {"kind": "zfs", "name": "tank/secret", "device": null, "where": "system", "xkb": null}]}"#,
        );
        let differ = At::Differ(vec![plain("us"), plain("de")]);
        for (kind, names, devices, at) in [
            // By name or by device; a kept header's is luks.
            ("luks", &["cryptroot"][..], &[][..], At::Layout(plain("us"))),
            (
                "luks",
                &["x", "home_crypt"],
                &["x"],
                At::Layout(plain("de")),
            ),
            (
                "luks_kept_header",
                &["x"],
                &["vdb1"],
                At::Layout(plain("de")),
            ),
            ("luks_kept_header", &["kept"], &[], At::NotAtStart),
            // One group of both: they differ, in the prompts' order, each once.
            (
                "luks",
                &["home_crypt", "cryptroot"],
                &["vdb1", "vda2"],
                differ,
            ),
            // An unknown layout, or one that isn't an XKB name, is unknown,
            // whatever the prompts before it say.
            ("zfs", &["tank/secret"], &[], At::Unknown),
            ("luks", &["bad"], &[], At::Unknown),
            ("luks", &["cryptroot", "bad"], &[], At::Unknown),
            // Another kind's entry of that name isn't it: no prompt asks a
            // GELI key here.  Nor is a name a device.
            ("geli", &["cryptroot"], &["vda2"], At::NotAtStart),
            ("luks", &["vda2"], &["cryptroot"], At::NotAtStart),
            // In no entry (review of open question 34: a `noauto` container,
            // a ZFS key read later): no start-up prompt asks it, whatever
            // `boot_prompt` says of the others.
            ("luks", &["x"], &[], At::NotAtStart),
            ("luks", &[], &[], At::NotAtStart),
        ] {
            assert_eq!(
                key_prompt(Some(&kb), kind, &list(names), &list(devices)),
                at,
                "{kind} {names:?} {devices:?}"
            );
        }
    }

    /// No `prompts` (a dump before it), or null (not known): `boot_prompt`'s.
    /// An empty list says that none asks.
    #[test]
    fn a_key_without_prompts() {
        // autorewritten
        let us = At::Layout(plain("us"));
        for (kb, at) in [
            (r#"{"boot_prompt": {"us_fallback": true}}"#, us.clone()),
            (
                r#"{"boot_prompt": {"us_fallback": true}, "prompts": null}"#,
                us,
            ),
            (
                r#"{"boot_prompt": {"us_fallback": true}, "prompts": []}"#,
                At::NotAtStart,
            ),
            (r#"{"boot_prompt": null}"#, At::Unknown),
        ] {
            assert_eq!(root(&json(kb)), at, "{kb}");
        }
        assert_eq!(key_prompt(None, "luks", &list(&["x"]), &[]), At::Unknown);
    }

    // Open question 47: the characters on other keys at two prompts.

    /// The characters of PASS that move, and those US can't type.
    fn moved(there: &[Xkb], pass: impl AsRef<[u8]>) -> (String, String) {
        let found = moved_chars(there, pass.as_ref());
        (
            found.moved.into_iter().collect(),
            found.untyped.into_iter().collect(),
        )
    }

    fn told(moved: &str, untyped: &str) -> (String, String) {
        (moved.to_string(), untyped.to_string())
    }

    #[test]
    fn the_keys_of_each_layout() {
        // autorewritten
        for keys in [&KEYS_US, &KEYS_DE, &KEYS_CH] {
            assert!(
                keys.iter().all(|level| level.chars().count() == 49),
                "49 keys a level: {keys:?}"
            );
        }
        assert_eq!(keys_of(&plain("us")), Some(&KEYS_US));
        for layout in ["de", "at"] {
            assert_eq!(keys_of(&plain(layout)), Some(&KEYS_DE));
            for variant in ["nodeadkeys", "deadacute", "deadgraveacute", "sundeadkeys"] {
                assert_eq!(keys_of(&with(layout, variant)), Some(&KEYS_DE), "{variant}");
            }
        }
        assert_eq!(keys_of(&plain("ch")), Some(&KEYS_CH));
        for variant in [
            "de_nodeadkeys",
            "de_sundeadkeys",
            "fr",
            "fr_nodeadkeys",
            "fr_sundeadkeys",
        ] {
            assert_eq!(keys_of(&with("ch", variant)), Some(&KEYS_CH), "{variant}");
        }
        for not_known in [
            with("us", "intl"),
            with("de", "neo"),
            with("de", ""),
            with("de", "fr"),
            with("ch", "nodeadkeys"),
            plain("fr"),
        ] {
            assert_eq!(keys_of(&not_known), None, "{not_known:?}");
        }
        // The same pairs as the start-up keyboard's screen names.
        for l in LAYOUTS.iter().filter(|l| l.layout != "us") {
            assert_eq!(
                keys_of(&Xkb::of(l)).is_some(),
                crate::app::strings::layout_moves(l.layout).is_some(),
                "{l:?}"
            );
        }
    }

    #[test]
    fn the_characters_that_move() {
        // autorewritten
        let german = [plain("us"), plain("de")];
        let swiss = [plain("us"), plain("ch")];
        // Letters but Y and Z, digits, space, comma and full stop stay;
        // so do ! $ and % against German, and % against Swiss German.
        let ascii: String = (' '..='~').collect();
        assert_eq!(
            moved(&german, &ascii),
            told("\"#&'()*+-/:;<=>?@YZ[\\]^_`yz{|}~", "")
        );
        assert_eq!(
            moved(&swiss, &ascii),
            told("!\"#$&'()*+-/:;<=>?@YZ[\\]^_`yz{|}~", "")
        );
        // Austrian is German's.
        assert_eq!(
            moved(&[plain("us"), with("at", "nodeadkeys")], "!y"),
            told("y", "")
        );
        // Each once, in Unicode's order, whichever layout is first.
        assert_eq!(moved(&german, "zzyZ"), told("Zyz", ""));
        assert_eq!(
            moved(&[plain("de"), plain("us")], "Zebra@home"),
            told("@Z", "")
        );
        // What moves in any of three.
        assert_eq!(
            moved(&[plain("de"), plain("us"), plain("ch")], "y$a"),
            told("$y", "")
        );
    }

    /// Characters US has no key for, and bytes that aren't text: apart from
    /// those only on other keys (review of open question 47).
    #[test]
    fn the_characters_us_cant_type() {
        let german = [plain("us"), plain("de")];
        assert_eq!(moved(&german, "Grüße y€ü"), told("y", "ßü€"));
        // One stand-in for all the bytes that aren't text; the rest counts.
        assert_eq!(moved(&german, b"a\xffb\xfez"), told("z", "\u{fffd}"));
        assert_eq!(moved(&german, b"y\xe2\x82"), told("y", "\u{fffd}"));
        // NUL isn't the tables' "no character".
        assert_eq!(moved(&german, "\0\t\x7f"), told("", "\0\t\x7f"));
    }

    /// Nothing is said of the characters without US and another layout this
    /// stick knows, and `partial` tells of a pair it doesn't.
    #[test]
    fn the_pairs_known() {
        // autorewritten
        let (us, de, ch, fr) = (plain("us"), plain("de"), plain("ch"), plain("fr"));
        for (there, compared, partial) in [
            (vec![us.clone(), de.clone()], true, false),
            (vec![us.clone(), de.clone(), ch.clone()], true, false),
            // Three prompts: the known pair, and there may be more.
            (vec![us.clone(), fr.clone(), de.clone()], true, true),
            (vec![us.clone(), fr.clone()], false, true),
            (vec![us.clone(), with("de", "neo")], false, true),
            (vec![with("us", "intl"), de.clone()], false, true),
            (vec![de.clone(), ch], false, true),
            // Only one layout: no pair.
            (vec![us.clone(), us.clone()], false, false),
            (vec![us], false, false),
            (vec![de], false, false),
            (vec![fr], false, false),
            (vec![], false, false),
        ] {
            let found = moved_chars(&there, "zä".as_bytes());
            let (moved, untyped) = if compared {
                (vec!['z'], vec!['ä'])
            } else {
                (vec![], vec![])
            };
            assert_eq!(
                found,
                Moved {
                    moved,
                    untyped,
                    partial
                },
                "{there:?}"
            );
        }
    }

    #[test]
    fn nothing_moved_whether_or_not_partial() {
        // autorewritten
        let found = |moved: &[char], untyped: &[char], partial| Moved {
            moved: moved.to_vec(),
            untyped: untyped.to_vec(),
            partial,
        };
        assert!(found(&[], &[], false).is_empty());
        assert!(found(&[], &[], true).is_empty());
        assert!(!found(&['y'], &[], false).is_empty());
        assert!(!found(&[], &['ü'], false).is_empty());
    }

    // The keyboard set, and the commands.

    #[test]
    fn the_keyboard_at_the_start() {
        // autorewritten
        for can_change in [true, false] {
            let keyboard = Keyboard::new(can_change);
            assert_eq!(
                (&keyboard.set, &keyboard.loaded),
                (&plain("us"), &plain("us"))
            );
            assert_eq!(keyboard.from, From::Default);
            assert_eq!(keyboard.can_change, can_change);
            assert!(keyboard.offered.is_empty());
        }
    }

    #[test]
    fn the_commands_that_set_a_layout() {
        // autorewritten
        assert_eq!((CKBCOMP, LOADKEYS), ("ckbcomp", "loadkeys"));
        assert_eq!(ckbcomp_args(&plain("de")), ["-layout", "de"]);
        assert_eq!(
            ckbcomp_args(&with("de", "nodeadkeys")),
            ["-layout", "de", "-variant", "nodeadkeys"]
        );
        assert_eq!(
            ckbcomp_args(&with("de", "")),
            ["-layout", "de", "-variant", ""]
        );
    }
}
