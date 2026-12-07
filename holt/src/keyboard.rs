//! The dump's `keyboard` section (holt-json.md, "The dump's new facts
//! (J15)", `keyboard`; rescue-screens.md, "What the screens need from
//! bko-holt", item 6): the machine's keyboard layout, so the stick can offer
//! it before the repository password, and the layout its start-up prompt
//! takes a disk passphrase in.
//!
//! ```text
//! "keyboard": {
//!   "console": {"source": "/etc/default/keyboard", "native": null, "cmdline": null},
//!   "boot_prompt": {"where": "initramfs", "builder": "initramfs-tools",
//!                   "native": null, "us_fallback": true,
//!                   "why": "initramfs.conf KEYMAP=n",
//!                   "xkb": {"layout": "us", "variant": null}},
//!   "xkb": {"source": "/etc/default/keyboard", "model": "pc105",
//!           "layout": "de", "variant": "nodeadkeys", "options": null},
//!   "desktop": null,
//!   "at_setup": null,
//!   "canonical": {"layout": "de", "variant": "nodeadkeys", "from": "xkb"},
//!   "notes": ["the start-up prompt uses US: initramfs.conf KEYMAP=n"]
//! }
//! ```
//!
//! - `console`: what the console loads at boot, in the platform's own name
//!   (`native`: Linux's kbd keymap, FreeBSD's vt or DragonFly's syscons
//!   keymap, wscons's encoding, illumos's layout), the file it came from,
//!   and a keymap on the running kernel's command line (Linux).
//! - `xkb`: the system's X11 default (the X server's config, Debian's
//!   /etc/default/keyboard, systemd's vconsole.conf `XKB*`).
//! - `canonical`: the layout in XKB's names, `from` `xkb` or `console`
//!   (a console name turned into XKB's by `TABLE` and its rules, as
//!   systemd's kbd-model-map does on Linux); null when neither says.
//! - `boot_prompt`: where an encrypted system's passphrase is typed at
//!   start-up (`initramfs`, `grub`, `loader`, `boot`, `none`), by which
//!   `builder`, with which `native` map, `us_fallback` when no map is
//!   loaded there (null: not known), `why` in words, and `xkb` its layout
//!   in XKB's names when known (US for `us_fallback`), for bko-rescue's
//!   "The keyboard at start-up".  Plymouth isn't told apart from its
//!   initramfs: it takes the keymap the initramfs loaded.
//! - `desktop`: the users' own layouts (KDE's kxkbrc, GNOME's dconf, Xfce's
//!   xfconf, sway, Hyprland, COSMIC), only with dump's
//!   `--keyboard-desktop` (open question 3); a list of `{source, layouts}`,
//!   deduplicated, with no user name or path; null without the flag.
//! - `at_setup`: always null here: the backup tool's to fill, with the
//!   layout the repository password was typed in at set-up.
//!
//! Every field may be null.  Files only, but illumos's `svcprop`.  Haiku's
//! `Key_map` is binary: null in version 1.

use crate::json::{Obj, Value};
use crate::other::Family;
use crate::sys::Sys;

/// The most of a configuration file read here.
const FILE_MAX: u64 = 64 << 10;
/// The most of a dconf database read (GNOME's input sources).
const DCONF_MAX: u64 = 8 << 20;
/// The most homes looked in with --keyboard-desktop.
const HOMES_MAX: usize = 64;

/// What the section needs besides the files: the family (None: Linux),
/// the dump's initramfs builder (`boot.initramfs.generator`) and its
/// `storage`, for whether a passphrase is asked at start-up.
pub(crate) struct Input<'a> {
    pub(crate) fam: Option<Family>,
    pub(crate) generator: Option<&'a str>,
    pub(crate) storage: &'a Value,
}

/// An XKB layout and variant.
pub(crate) type Xkb = (String, Option<String>);

fn small(sys: &Sys, abs: &str) -> Option<String> {
    if sys.file_size(abs)? > FILE_MAX {
        return None;
    }
    sys.read(abs)
}

fn nonempty(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// `KEY=value` (quotes off, the last one) from a shell-like file.
fn assignment(sys: &Sys, abs: &str, key: &str) -> Option<String> {
    let t = small(sys, abs)?;
    nonempty(
        crate::boot::parse_shell_assignments(&t)
            .into_iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v),
    )
}

/// A name as safe to put in the dump: printable ASCII, no blanks, at most
/// 64 bytes.
fn word(s: &str) -> Option<String> {
    let s = s.trim().trim_matches(|c| c == '"' || c == '\'');
    (!s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_graphic()))
        .then(|| s.to_string())
}

// ---- the console ------------------------------------------------------------

struct Console {
    source: Option<String>,
    native: Option<String>,
    cmdline: Option<String>,
}

/// A keymap file's name without its directory and extension
/// (/etc/keymap/de-latin1.bmap.gz, de-latin1.map).
fn keymap_name(p: &str) -> Option<String> {
    let base = p.rsplit('/').next().unwrap_or(p);
    let mut base = base;
    for ext in [".gz", ".bmap", ".map", ".kmap", ".kbd"] {
        base = base.strip_suffix(ext).unwrap_or(base);
    }
    word(base)
}

fn linux_console(sys: &Sys) -> Console {
    let cmdline = sys.read("/proc/cmdline").and_then(|c| {
        c.split_whitespace()
            .filter_map(|w| {
                w.strip_prefix("rd.vconsole.keymap=")
                    .or_else(|| w.strip_prefix("vconsole.keymap="))
            })
            .last()
            .and_then(word)
    });
    let found = |source: &str, native: Option<String>| Console {
        source: Some(source.to_string()),
        native,
        cmdline: cmdline.clone(),
    };
    let tries: [(&str, &str); 4] = [
        // systemd (vconsole.conf(5)), NixOS's generated one included.
        ("/etc/vconsole.conf", "KEYMAP"),
        // OpenRC (Gentoo, Artix).
        ("/etc/conf.d/keymaps", "keymap"),
        // Void.
        ("/etc/rc.conf", "KEYMAP"),
        // Mageia, PCLinuxOS, old SUSE.
        ("/etc/sysconfig/keyboard", "KEYTABLE"),
    ];
    for (f, k) in tries {
        if let Some(v) = assignment(sys, f, k).and_then(|v| keymap_name(&v)) {
            return found(f, Some(v));
        }
    }
    // Alpine: loadkmap's binary map, named by its file.
    if let Some(v) = assignment(sys, "/etc/conf.d/loadkmap", "KEYMAP").and_then(|v| keymap_name(&v)) {
        return found("/etc/conf.d/loadkmap", Some(v));
    }
    // Slackware: rc.keymap's loadkeys line.
    if let Some(t) = small(sys, "/etc/rc.d/rc.keymap") {
        let v = t
            .lines()
            .map(str::trim)
            .filter(|l| !l.starts_with('#'))
            .find_map(|l| {
                let mut w = l.split_whitespace();
                w.find(|x| x.ends_with("loadkeys"))?;
                w.find(|x| !x.starts_with('-')).and_then(keymap_name)
            });
        if v.is_some() {
            return found("/etc/rc.d/rc.keymap", v);
        }
    }
    // Debian's family and Chimera: setupcon compiles the console's map from
    // the XKB values (keyboard(5)), so there is no native name.
    if sys.is_file("/etc/default/keyboard") {
        return found("/etc/default/keyboard", None);
    }
    Console {
        source: None,
        native: None,
        cmdline,
    }
}

fn other_console(sys: &Sys, fam: Family) -> Console {
    let none = Console {
        source: None,
        native: None,
        cmdline: None,
    };
    let found = |source: &str, native: String| Console {
        source: Some(source.to_string()),
        native: Some(native),
        cmdline: None,
    };
    match fam {
        Family::FreeBsd | Family::DragonFly => {
            // rc.conf(5): keymap=, rc.conf.local after it.
            let mut v = None;
            for f in ["/etc/rc.conf", "/etc/rc.conf.local"] {
                if let Some(k) = assignment(sys, f, "keymap").and_then(|k| keymap_name(&k)) {
                    v = Some((f, k));
                }
            }
            v.map_or(none, |(f, k)| found(f, k))
        }
        Family::NetBsd => small(sys, "/etc/wscons.conf")
            .and_then(|t| {
                t.lines()
                    .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
                    .filter_map(|l| {
                        let mut w = l.split_whitespace();
                        (w.next() == Some("encoding")).then(|| w.next().and_then(word))?
                    })
                    .last()
            })
            .map_or(none, |e| found("/etc/wscons.conf", e)),
        Family::OpenBsd => small(sys, "/etc/kbdtype")
            .and_then(|t| t.split_whitespace().next().and_then(word))
            .map_or(none, |e| found("/etc/kbdtype", e)),
        Family::Illumos => sys
            .run(
                "svcprop",
                &["-p", "keymap/layout", "svc:/system/keymap:default"],
            )
            .and_then(|o| o.lines().next().and_then(word))
            .map_or(none, |l| found("svc:/system/keymap:default", l)),
        _ => none,
    }
}

// ---- XKB --------------------------------------------------------------------

struct XkbConf {
    source: String,
    model: Option<String>,
    layout: Option<String>,
    variant: Option<String>,
    options: Option<String>,
}

/// An X server config's `Option "XkbLayout" "de"` lines.
fn xorg_conf(sys: &Sys, abs: &str) -> Option<XkbConf> {
    let t = small(sys, abs)?;
    let mut c = XkbConf {
        source: abs.to_string(),
        model: None,
        layout: None,
        variant: None,
        options: None,
    };
    for l in t.lines() {
        let l = l.split('#').next().unwrap_or("").trim();
        let q: Vec<&str> = l.split('"').collect();
        if !l.starts_with("Option") || q.len() < 4 {
            continue;
        }
        let v = nonempty(Some(q[3].to_string())).and_then(|v| word(&v));
        match q[1].to_ascii_lowercase().as_str() {
            "xkblayout" => c.layout = v,
            "xkbvariant" => c.variant = v,
            "xkbmodel" => c.model = v,
            "xkboptions" => c.options = v,
            _ => {}
        }
    }
    c.layout.is_some().then_some(c)
}

fn shell_xkb(sys: &Sys, abs: &str, keys: [&str; 4]) -> Option<XkbConf> {
    let g = |k: &str| assignment(sys, abs, k).and_then(|v| word(&v));
    let c = XkbConf {
        source: abs.to_string(),
        model: g(keys[0]),
        layout: g(keys[1]),
        variant: g(keys[2]),
        options: g(keys[3]),
    };
    c.layout.is_some().then_some(c)
}

fn xkb(sys: &Sys, fam: Option<Family>) -> Option<XkbConf> {
    let dirs: &[&str] = match fam {
        None => &["/etc/X11/xorg.conf.d"],
        Some(Family::Haiku) => return None,
        Some(_) => &["/usr/local/etc/X11/xorg.conf.d", "/etc/X11/xorg.conf.d"],
    };
    for d in dirs {
        for f in sys.list(d) {
            if f.ends_with(".conf") {
                if let Some(c) = xorg_conf(sys, &format!("{d}/{f}")) {
                    return Some(c);
                }
            }
        }
    }
    let files: &[&str] = match fam {
        None => &["/etc/X11/xorg.conf"],
        _ => &["/usr/local/etc/X11/xorg.conf", "/etc/X11/xorg.conf"],
    };
    if let Some(c) = files.iter().find_map(|f| xorg_conf(sys, f)) {
        return Some(c);
    }
    if fam.is_some() {
        return None;
    }
    shell_xkb(
        sys,
        "/etc/default/keyboard",
        ["XKBMODEL", "XKBLAYOUT", "XKBVARIANT", "XKBOPTIONS"],
    )
    .or_else(|| {
        shell_xkb(
            sys,
            "/etc/vconsole.conf",
            ["XKBMODEL", "XKBLAYOUT", "XKBVARIANT", "XKBOPTIONS"],
        )
    })
    .or_else(|| {
        shell_xkb(
            sys,
            "/etc/sysconfig/keyboard",
            ["XkbModel", "XkbLayout", "XkbVariant", "XkbOptions"],
        )
    })
}

/// The first layout of an XKB list (`de,us`) and its variant (`nodeadkeys,`).
fn first_xkb(layout: &str, variant: Option<&str>) -> Option<Xkb> {
    let l = layout.split(',').next()?.trim();
    if !xkb_name(l) {
        return None;
    }
    let v = variant
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|v| xkb_name(v))
        .map(str::to_string);
    Some((l.to_string(), v))
}

/// XKB's own form of a name (as bko-rescue's `keyboard::xkb_name`).
fn xkb_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

// ---- console names to XKB's --------------------------------------------------

/// Linux's kbd keymaps with no rule-made counterpart: systemd's
/// kbd-model-map, the rows that matter (console name, layout, variant).
const LINUX_TABLE: &[(&str, &str, Option<&str>)] = &[
    ("de-latin1-nodeadkeys", "de", Some("nodeadkeys")),
    ("de-nodeadkeys", "de", Some("nodeadkeys")),
    ("de-mobii", "de", None),
    ("fr_CH", "ch", Some("fr")),
    ("fr_CH-latin1", "ch", Some("fr")),
    ("fr-latin9", "fr", Some("latin9")),
    ("fr-bepo", "fr", Some("bepo")),
    ("fr-bepo-latin9", "fr", Some("bepo")),
    ("sg", "ch", None),
    ("sg-latin1", "ch", None),
    ("sg-latin1-lk450", "ch", None),
    ("cf", "ca", None),
    ("br-abnt2", "br", None),
    ("br-abnt", "br", None),
    ("jp106", "jp", None),
    ("trq", "tr", None),
    ("trf", "tr", Some("f")),
    ("cz-us-qwertz", "cz", None),
    ("cz-qwerty", "cz", Some("qwerty")),
    ("sk-qwerty", "sk", Some("qwerty")),
    ("sk-qwertz", "sk", None),
    ("pl2", "pl", None),
    ("hu101", "hu", None),
    ("it2", "it", None),
    ("ru1", "ru", None),
    ("ru2", "ru", None),
    ("ru-ms", "ru", None),
    ("slovene", "si", None),
    ("croat", "hr", None),
    ("et", "ee", None),
    ("et-nodeadkeys", "ee", Some("nodeadkeys")),
    ("la-latin1", "latam", None),
    ("dvorak", "us", Some("dvorak")),
    ("dvorak-programmer", "us", Some("dvp")),
    ("us-acentos", "us", Some("intl")),
    ("colemak", "us", Some("colemak")),
    ("mac-us", "us", Some("mac")),
    ("mac-de-latin1-nodeadkeys", "de", Some("mac_nodeadkeys")),
    ("mac-de-latin1", "de", Some("mac")),
    ("uk", "gb", None),
    ("sv-latin1", "se", None),
    ("se-lat6", "se", None),
    ("is-latin1", "is", None),
    ("is-latin1-us", "is", None),
    ("bg_bds-utf8", "bg", None),
    ("by", "by", None),
    ("il", "il", None),
    ("ua-utf", "ua", None),
    ("gr", "gr", None),
];

/// Country and language words in console names, to XKB layouts (and a
/// variant): Linux kbd's, FreeBSD's vt and syscons's (DragonFly's), wscons's
/// (NetBSD, OpenBSD) and illumos's names, lower-cased, `-` and `_` taken out.
const WORDS: &[(&str, &str, Option<&str>)] = &[
    ("us", "us", None),
    ("usenglish", "us", None),
    ("uk", "gb", None),
    ("gb", "gb", None),
    ("british", "gb", None),
    ("ukenglish", "gb", None),
    ("de", "de", None),
    ("german", "de", None),
    ("at", "at", None),
    ("fr", "fr", None),
    ("french", "fr", None),
    ("be", "be", None),
    ("belgian", "be", None),
    ("ch", "ch", None),
    ("sg", "ch", None),
    ("swissgerman", "ch", None),
    ("sf", "ch", Some("fr")),
    ("swissfrench", "ch", Some("fr")),
    ("es", "es", None),
    ("spanish", "es", None),
    ("it", "it", None),
    ("italian", "it", None),
    ("pt", "pt", None),
    ("portuguese", "pt", None),
    ("br", "br", None),
    ("brazilian", "br", None),
    ("nl", "nl", None),
    ("dutch", "nl", None),
    ("dk", "dk", None),
    ("danish", "dk", None),
    ("no", "no", None),
    ("norwegian", "no", None),
    ("se", "se", None),
    ("sv", "se", None),
    ("swedish", "se", None),
    ("fi", "fi", None),
    ("finnish", "fi", None),
    ("is", "is", None),
    ("icelandic", "is", None),
    ("pl", "pl", None),
    ("polish", "pl", None),
    ("cz", "cz", None),
    ("cs", "cz", None),
    ("czech", "cz", None),
    ("sk", "sk", None),
    ("slovak", "sk", None),
    ("slovakian", "sk", None),
    ("hu", "hu", None),
    ("hungarian", "hu", None),
    ("ru", "ru", None),
    ("russian", "ru", None),
    ("ua", "ua", None),
    ("ukrainian", "ua", None),
    ("by", "by", None),
    ("gr", "gr", None),
    ("el", "gr", None),
    ("greek", "gr", None),
    ("tr", "tr", None),
    ("turkish", "tr", None),
    ("turkishq", "tr", None),
    ("turkishf", "tr", Some("f")),
    ("jp", "jp", None),
    ("japanese", "jp", None),
    ("kr", "kr", None),
    ("korean", "kr", None),
    ("ca", "ca", None),
    ("frca", "ca", None),
    ("frenchcanadian", "ca", None),
    ("canadianbilingual", "ca", Some("multix")),
    ("la", "latam", None),
    ("latam", "latam", None),
    ("latinamerican", "latam", None),
    ("ee", "ee", None),
    ("estonian", "ee", None),
    ("lt", "lt", None),
    ("lithuanian", "lt", None),
    ("lv", "lv", None),
    ("latvian", "lv", None),
    ("si", "si", None),
    ("slovene", "si", None),
    ("slovenian", "si", None),
    ("hr", "hr", None),
    ("croatian", "hr", None),
    ("ro", "ro", None),
    ("romanian", "ro", None),
    ("bg", "bg", None),
    ("bulgarian", "bg", None),
    ("mk", "mk", None),
    ("macedonian", "mk", None),
    ("il", "il", None),
    ("hebrew", "il", None),
    ("ara", "ara", None),
    ("arabic", "ara", None),
];

/// Variant words in console names, to XKB variants: None, a word that
/// names no variant (an encoding, `acc`: XKB's layouts have dead keys).
const VARIANTS: &[(&str, Option<&str>)] = &[
    ("nodeadkeys", Some("nodeadkeys")),
    ("noacc", Some("nodeadkeys")),
    ("nodead", Some("nodeadkeys")),
    ("dvorak", Some("dvorak")),
    ("colemak", Some("colemak")),
    ("macbook", Some("mac")),
    ("mac", Some("mac")),
    ("intl", Some("intl")),
    ("fr", Some("fr")),
    ("acc", None),
    ("iso", None),
    ("iso2", None),
    ("iso5", None),
    ("latin1", None),
    ("latin2", None),
    ("latin9", None),
    ("latin0", None),
    ("utf8", None),
    ("utf", None),
    ("cp850", None),
    ("cp437", None),
    ("cp866", None),
    ("koi8r", None),
    ("koi8u", None),
    ("pc", None),
    ("kbd", None),
    ("std", None),
];

/// wscons's encoding flags that change no layout (wsconsctl(8)).
const WSCONS_FLAGS: &[&str] = &["swapctrlcaps", "metaesc", "iopener", "declk", "nodead_off"];

fn key(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// A console name in XKB's names, and a note when a part of it had no
/// counterpart (the layout kept, the variant left out).  None: the layout
/// itself is unknown.
pub(crate) fn to_xkb(fam: Option<Family>, native: &str) -> Option<(Xkb, Option<String>)> {
    if fam.is_none() {
        if let Some(&(_, l, v)) = LINUX_TABLE.iter().find(|r| r.0 == native) {
            return Some(((l.to_string(), v.map(str::to_string)), None));
        }
    }
    let name = native.strip_suffix(".kbd").unwrap_or(native);
    // Linux names part by '-' (de-latin1-nodeadkeys); the BSDs' and
    // wscons's by '.' (de.noacc, german.iso.acc, de.nodead); illumos's
    // are one word (Swiss-German).
    let parts: Vec<&str> = match fam {
        None => name.split('-').collect(),
        Some(Family::Illumos) => vec![name],
        Some(_) => name.split('.').collect(),
    };
    let (first, rest) = parts.split_first()?;
    let &(_, layout, mut variant) = WORDS.iter().find(|w| w.0 == key(first))?;
    let mut unknown: Vec<&str> = Vec::new();
    for p in rest {
        if WSCONS_FLAGS.contains(p) {
            continue;
        }
        match VARIANTS.iter().find(|v| v.0 == key(p)) {
            Some(&(_, Some(v))) if variant.is_none() => variant = Some(v),
            Some(_) => {}
            None => unknown.push(p),
        }
    }
    let note = (!unknown.is_empty()).then(|| {
        format!(
            "the console keymap {native}'s {} has no XKB variant in bko-holt's table: the layout {layout} is given without it",
            unknown.join(".")
        )
    });
    Some(((layout.to_string(), variant.map(str::to_string)), note))
}

// ---- the start-up prompt -------------------------------------------------------

/// Whether any string in V, at any depth, passes `f` (its key and value).
fn any_str(v: &Value, f: &dyn Fn(&str, &str) -> bool) -> bool {
    match v {
        Value::Arr(a) => a.iter().any(|x| any_str(x, f)),
        Value::Obj(o) => o.iter().any(|(k, x)| match x {
            Value::Str(s) => f(k, s),
            _ => any_str(x, f),
        }),
        _ => false,
    }
}

struct Prompt {
    where_: &'static str,
    builder: Option<String>,
    native: Option<String>,
    us_fallback: Option<bool>,
    why: String,
    xkb: Option<Xkb>,
}

fn us() -> Option<Xkb> {
    Some(("us".to_string(), None))
}

/// Whether the Linux system asks for a disk passphrase at start-up: a
/// crypttab entry, a LUKS container, or a ZFS key read at a prompt.
fn linux_encrypted(storage: &Value) -> Option<&'static str> {
    if !storage.arr_at(&["crypttab"]).is_empty() {
        return Some("crypttab has entries");
    }
    if any_str(storage, &|k, s| k == "type" && s == "crypto_LUKS") {
        return Some("a LUKS container");
    }
    if any_str(storage, &|k, s| k == "keylocation" && s == "prompt") {
        return Some("a ZFS dataset's key is read at a prompt");
    }
    None
}

/// A file's lines, its own and its drop-ins', in order (the drop-ins
/// sorted), for settings whose last one wins.
fn with_dropins(sys: &Sys, file: &str, dirs: &[&str], ext: &str) -> String {
    let mut t = small(sys, file).unwrap_or_default();
    for d in dirs {
        for f in sys.list(d) {
            if f.ends_with(ext) {
                t.push('\n');
                t.push_str(&small(sys, &format!("{d}/{f}")).unwrap_or_default());
            }
        }
    }
    t
}

/// The value of the last `KEY=` in T (shell words joined).
fn last_assign(t: &str, key: &str) -> Option<String> {
    crate::boot::parse_shell_assignments(t)
        .into_iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
}

/// The initramfs's prompt map, by its builder.
fn initramfs_prompt(sys: &Sys, builder: Option<&str>, console: &Console, xkb: Option<&Xkb>) -> Prompt {
    let native = console.cmdline.clone().or_else(|| console.native.clone());
    let to = |n: &Option<String>| n.as_deref().and_then(|n| to_xkb(None, n)).map(|x| x.0);
    let mk = |native: Option<String>, us_fallback: Option<bool>, why: String, x: Option<Xkb>| Prompt {
        where_: "initramfs",
        builder: builder.map(str::to_string),
        native,
        us_fallback,
        why,
        xkb: x,
    };
    let loads = |why: String| {
        if native.is_some() {
            let x = to(&native);
            mk(native.clone(), Some(false), why, x)
        } else {
            mk(
                None,
                Some(true),
                format!("{why}, but no console keymap is named"),
                us(),
            )
        }
    };
    let fallback = |why: String| mk(None, Some(true), why, us());
    match builder {
        Some("initramfs-tools") => {
            let t = with_dropins(
                sys,
                "/etc/initramfs-tools/initramfs.conf",
                &["/etc/initramfs-tools/conf.d"],
                "",
            );
            let k = last_assign(&t, "KEYMAP").unwrap_or_else(|| "n".to_string());
            if matches!(k.to_ascii_lowercase().as_str(), "y" | "yes") {
                // setupcon's map, compiled from /etc/default/keyboard.
                mk(None, Some(false), format!("initramfs.conf KEYMAP={k}"), xkb.cloned())
            } else {
                fallback(format!("initramfs.conf KEYMAP={k}"))
            }
        }
        Some("dracut") => {
            let t = with_dropins(
                sys,
                "/etc/dracut.conf",
                &["/usr/lib/dracut/dracut.conf.d", "/etc/dracut.conf.d"],
                ".conf",
            );
            let omitted = t.lines().any(|l| {
                let l = l.split('#').next().unwrap_or("");
                l.contains("omit_dracutmodules") && l.split(['"', ' ', '=', '+']).any(|w| w == "i18n")
            });
            if omitted {
                fallback("dracut.conf omits the i18n module".to_string())
            } else {
                loads("dracut's i18n module loads vconsole.conf's KEYMAP".to_string())
            }
        }
        Some("mkinitcpio") => {
            let t = with_dropins(sys, "/etc/mkinitcpio.conf", &["/etc/mkinitcpio.conf.d"], ".conf");
            let hooks: Vec<String> = t
                .lines()
                .map(|l| l.split('#').next().unwrap_or("").trim())
                .filter_map(|l| l.strip_prefix("HOOKS="))
                .last()
                .map(|h| {
                    h.trim_matches(|c| c == '(' || c == ')' || c == '"')
                        .split_whitespace()
                        .map(|w| w.trim_matches(|c| c == '(' || c == ')' || c == '"').to_string())
                        .collect()
                })
                .unwrap_or_default();
            let at = |names: &[&str]| hooks.iter().position(|h| names.contains(&h.as_str()));
            let km = at(&["keymap", "sd-vconsole"]);
            let enc = at(&["encrypt", "sd-encrypt"]);
            match (km, enc) {
                (Some(k), Some(e)) if k > e => fallback(format!(
                    "mkinitcpio HOOKS has {} after {}",
                    hooks[k], hooks[e]
                )),
                (Some(k), _) => loads(format!("mkinitcpio HOOKS has {}", hooks[k])),
                (None, _) => fallback("mkinitcpio HOOKS has neither keymap nor sd-vconsole".to_string()),
            }
        }
        Some("booster") => {
            let on = small(sys, "/etc/booster.yaml").is_some_and(|t| {
                t.lines().any(|l| {
                    let l = l.split('#').next().unwrap_or("").trim();
                    l.strip_prefix("vconsole:")
                        .is_some_and(|v| v.trim() == "true")
                })
            });
            if on {
                loads("booster.yaml vconsole: true".to_string())
            } else {
                fallback("booster.yaml has no vconsole: true".to_string())
            }
        }
        Some("mkinitfs") => {
            let f = assignment(sys, "/etc/mkinitfs/mkinitfs.conf", "features").unwrap_or_default();
            if f.split_whitespace().any(|w| w == "keymap") {
                loads("mkinitfs.conf features has keymap".to_string())
            } else {
                fallback("mkinitfs.conf features has no keymap".to_string())
            }
        }
        Some(b) => mk(
            None,
            None,
            format!("{b}'s start-up prompt map isn't known to bko-holt"),
            None,
        ),
        None => mk(
            None,
            None,
            "the initramfs builder isn't known".to_string(),
            None,
        ),
    }
}

fn boot_prompt(sys: &Sys, inp: &Input<'_>, console: &Console, xkb: Option<&Xkb>) -> Prompt {
    let none = |why: &str| Prompt {
        where_: "none",
        builder: None,
        native: None,
        us_fallback: None,
        why: why.to_string(),
        xkb: None,
    };
    let us_at = |where_: &'static str, builder: &str, why: &str| Prompt {
        where_,
        builder: Some(builder.to_string()),
        native: None,
        us_fallback: Some(true),
        why: why.to_string(),
        xkb: us(),
    };
    match inp.fam {
        None => {
            let Some(enc) = linux_encrypted(inp.storage) else {
                return none("no encrypted container asks for a passphrase at start-up");
            };
            let grub = with_dropins(sys, "/etc/default/grub", &["/etc/default/grub.d"], ".cfg");
            let cryptodisk = last_assign(&grub, "GRUB_ENABLE_CRYPTODISK")
                .is_some_and(|v| matches!(v.as_str(), "y" | "true"));
            if cryptodisk {
                // GRUB's own prompt (Manjaro's LUKS1 /boot): US unless
                // grub.cfg loads a keymap (grub-kbdcomp's .gkb).
                let km = ["/boot/grub/grub.cfg", "/boot/grub2/grub.cfg"]
                    .iter()
                    .filter_map(|f| sys.read(f))
                    .flat_map(|t| {
                        t.lines()
                            .map(str::trim)
                            .filter_map(|l| l.strip_prefix("keymap "))
                            .filter_map(keymap_name)
                            .collect::<Vec<_>>()
                    })
                    .next();
                return match km {
                    Some(k) => {
                        let x = to_xkb(None, &k).map(|x| x.0);
                        Prompt {
                            where_: "grub",
                            builder: Some("grub".to_string()),
                            native: Some(k),
                            us_fallback: Some(false),
                            why: format!("GRUB_ENABLE_CRYPTODISK=y ({enc}), and grub.cfg loads a keymap"),
                            xkb: x,
                        }
                    }
                    None => us_at(
                        "grub",
                        "grub",
                        &format!("GRUB_ENABLE_CRYPTODISK=y ({enc}), and grub.cfg loads no keymap"),
                    ),
                };
            }
            initramfs_prompt(sys, inp.generator, console, xkb)
        }
        Some(Family::FreeBsd) => {
            if any_str(inp.storage, &|k, s| k == "type" && s == "geli") {
                us_at("loader", "loader", "FreeBSD's loader asks for GELI passphrases with no keymap")
            } else {
                none("no GELI provider")
            }
        }
        Some(Family::OpenBsd) => {
            if any_str(inp.storage, &|_, s| s == "CRYPTO") {
                us_at("boot", "boot", "OpenBSD's boot asks for a softraid CRYPTO passphrase with no keymap")
            } else {
                none("no softraid CRYPTO volume")
            }
        }
        Some(_) => none("bko-holt restores no encrypted start-up on this system"),
    }
}

// ---- the users' desktops (--keyboard-desktop) ---------------------------------

/// The homes of the users who can log in: /etc/passwd's, uid 1000 and up
/// (and below 60000), whose home is a directory.
fn homes(sys: &Sys) -> Vec<String> {
    let Some(t) = small(sys, "/etc/passwd") else {
        return Vec::new();
    };
    let mut v: Vec<String> = t
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let uid: u32 = f.get(2)?.parse().ok()?;
            let home = *f.get(5)?;
            ((1000..60000).contains(&uid) && home.starts_with('/') && home.len() > 1 && !home.contains(".."))
                .then(|| home.trim_end_matches('/').to_string())
        })
        .filter(|h| sys.is_dir(h))
        .collect();
    v.sort();
    v.dedup();
    v.truncate(HOMES_MAX);
    v
}

/// XKB layouts from two comma lists, in order (`de,us` and `nodeadkeys,`).
fn pairs(layouts: &str, variants: Option<&str>) -> Vec<Xkb> {
    let vs: Vec<&str> = variants.map(|v| v.split(',').collect()).unwrap_or_default();
    layouts
        .split(',')
        .enumerate()
        .filter_map(|(i, l)| {
            let l = l.trim();
            xkb_name(l).then(|| {
                let v = vs
                    .get(i)
                    .map(|v| v.trim())
                    .filter(|v| xkb_name(v))
                    .map(str::to_string);
                (l.to_string(), v)
            })
        })
        .collect()
}

/// KDE's kxkbrc: [Layout] `LayoutList`, `VariantList`, when `Use` isn't false.
fn kxkbrc(t: &str) -> Vec<Xkb> {
    let mut sect = "";
    let (mut layouts, mut variants, mut use_) = (None, None, true);
    for l in t.lines() {
        let l = l.trim();
        if l.starts_with('[') {
            sect = l;
            continue;
        }
        if sect != "[Layout]" {
            continue;
        }
        match l.split_once('=') {
            Some(("LayoutList", v)) => layouts = Some(v.to_string()),
            Some(("VariantList", v)) => variants = Some(v.to_string()),
            Some(("Use", v)) => use_ = v.trim() != "false",
            _ => {}
        }
    }
    match (use_, layouts) {
        (true, Some(l)) => pairs(&l, variants.as_deref()),
        _ => Vec::new(),
    }
}

/// Xfce's xfconf keyboard-layout.xml: `XkbLayout` and `XkbVariant`.
fn xfconf(t: &str) -> Vec<Xkb> {
    let prop = |name: &str| -> Option<String> {
        let at = t.find(&format!("name=\"{name}\""))?;
        let rest = &t[at..];
        let end = rest.find('>')?;
        let v = rest[..end].split("value=\"").nth(1)?;
        Some(v.split('"').next()?.to_string())
    };
    prop("XkbLayout").map_or_else(Vec::new, |l| pairs(&l, prop("XkbVariant").as_deref()))
}

/// sway's `input ... xkb_layout de,us` and Hyprland's `kb_layout = de,us`.
fn wm_config(t: &str, layout_key: &str, variant_key: &str) -> Vec<Xkb> {
    let find = |k: &str| -> Option<String> {
        t.lines()
            .map(|l| l.split('#').next().unwrap_or("").trim())
            .filter_map(|l| {
                let at = l.find(k)?;
                let rest = l[at + k.len()..].trim_start();
                let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
                let v = rest
                    .trim_end_matches('}')
                    .trim()
                    .trim_matches(|c| c == '"' || c == '\'');
                (!v.is_empty()).then(|| v.to_string())
            })
            .next()
    };
    find(layout_key).map_or_else(Vec::new, |l| pairs(&l, find(variant_key).as_deref()))
}

/// COSMIC's `xkb_config` (RON): `layout: "de,us", variant: "nodeadkeys,"`.
fn cosmic(t: &str) -> Vec<Xkb> {
    let field = |k: &str| -> Option<String> {
        let at = t.find(&format!("{k}:"))?;
        let rest = &t[at + k.len() + 1..];
        let s = rest.split('"').nth(1)?;
        Some(s.to_string())
    };
    field("layout").map_or_else(Vec::new, |l| pairs(&l, field("variant").as_deref()))
}

/// GNOME's input sources from a dconf database (`~/.config/dconf/user`, a
/// GVDB file): `/org/gnome/desktop/input-sources/sources`, an `a(ss)` of
/// ("xkb", "de+nodeadkeys") and the like; other kinds (ibus) left out.
fn dconf(b: &[u8]) -> Vec<Xkb> {
    gvdb_value(b, "/org/gnome/desktop/input-sources/sources")
        .and_then(|(v, ty)| (ty == b"a(ss)").then(|| array_ss(v)))
        .unwrap_or_default()
        .into_iter()
        .filter(|(kind, _)| kind == "xkb")
        .filter_map(|(_, id)| {
            let (l, v) = id.split_once('+').map_or((id.as_str(), None), |(l, v)| (l, Some(v)));
            xkb_name(l).then(|| {
                (
                    l.to_string(),
                    v.filter(|v| xkb_name(v)).map(str::to_string),
                )
            })
        })
        .collect()
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A GVDB file's value for KEY (GLib's gvdb-format.h, little-endian only):
/// the variant's bytes and its type string.
fn gvdb_value<'a>(b: &'a [u8], key: &str) -> Option<(&'a [u8], &'a [u8])> {
    if b.get(..8)? != b"GVariant" {
        return None;
    }
    let (rs, re) = (u32_at(b, 16)? as usize, u32_at(b, 20)? as usize);
    let root = b.get(rs..re)?;
    let n_bloom = (u32_at(root, 0)? & 0x07ff_ffff) as usize;
    let n_buckets = u32_at(root, 4)? as usize;
    let items_at = 8usize.checked_add(n_bloom.checked_mul(4)?)?.checked_add(n_buckets.checked_mul(4)?)?;
    let items = root.get(items_at..)?;
    let n = items.len() / 24;
    if n > 1 << 20 {
        return None;
    }
    // Each item's key is its parent's key and its own part.
    let part = |i: usize| -> Option<(u32, &'a [u8], u8, usize, usize)> {
        let it = items.get(i * 24..i * 24 + 24)?;
        let parent = u32::from_le_bytes(it[4..8].try_into().ok()?);
        let ks = u32::from_le_bytes(it[8..12].try_into().ok()?) as usize;
        let kl = usize::from(u16::from_le_bytes(it[12..14].try_into().ok()?));
        let ty = it[14];
        let vs = u32::from_le_bytes(it[16..20].try_into().ok()?) as usize;
        let ve = u32::from_le_bytes(it[20..24].try_into().ok()?) as usize;
        Some((parent, b.get(ks..ks.checked_add(kl)?)?, ty, vs, ve))
    };
    let full = |mut i: usize| -> Option<Vec<u8>> {
        let mut parts: Vec<&[u8]> = Vec::new();
        for _ in 0..64 {
            let (parent, k, ..) = part(i)?;
            parts.push(k);
            if parent == u32::MAX {
                parts.reverse();
                return Some(parts.concat());
            }
            i = parent as usize;
            if i >= n {
                return None;
            }
        }
        None
    };
    for i in 0..n {
        let (_, k, ty, vs, ve) = part(i)?;
        if ty != b'v' || !key.as_bytes().ends_with(k) {
            continue;
        }
        if full(i).as_deref() != Some(key.as_bytes()) {
            continue;
        }
        // A serialised variant: the value, a nul, its type.
        let v = b.get(vs..ve)?;
        let nul = v.iter().rposition(|c| *c == 0)?;
        return Some((&v[..nul], &v[nul + 1..]));
    }
    None
}

/// The size of a GVariant container's framing offsets.
fn offset_size(n: usize) -> usize {
    match n {
        0..=0xff => 1,
        0x100..=0xffff => 2,
        _ => 4,
    }
}

fn read_off(b: &[u8], at: usize, size: usize) -> Option<usize> {
    let s = b.get(at..at + size)?;
    let mut n: usize = 0;
    for (i, x) in s.iter().enumerate() {
        n |= usize::from(*x) << (8 * i);
    }
    Some(n)
}

/// A serialised GVariant `a(ss)`.
fn array_ss(v: &[u8]) -> Vec<(String, String)> {
    let n = v.len();
    if n == 0 {
        return Vec::new();
    }
    let os = offset_size(n);
    let Some(fo) = read_off(v, n - os, os).filter(|f| *f <= n - os) else {
        return Vec::new();
    };
    let count = (n - fo) / os;
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..count.min(64) {
        let Some(end) = read_off(v, fo + i * os, os).filter(|e| *e >= start && *e <= fo) else {
            break;
        };
        if let Some(t) = tuple_ss(&v[start..end]) {
            out.push(t);
        }
        start = end;
    }
    out
}

/// A serialised GVariant `(ss)`: the first string's end is the tuple's last
/// framing offset.
fn tuple_ss(t: &[u8]) -> Option<(String, String)> {
    let n = t.len();
    let os = offset_size(n);
    let e1 = read_off(t, n.checked_sub(os)?, os)?;
    let a = t.get(..e1)?;
    let b = t.get(e1..n - os)?;
    let s = |x: &[u8]| -> Option<String> {
        let x = x.strip_suffix(&[0])?;
        std::str::from_utf8(x).ok().map(str::to_string)
    };
    Some((s(a)?, s(b)?))
}

/// The users' desktop layouts (--keyboard-desktop): per kind of desktop
/// config, every user's list as found, the same list once.
fn desktop(sys: &Sys) -> Value {
    type Reader = fn(&str) -> Vec<Xkb>;
    const FILES: &[(&str, &str, Reader)] = &[
        ("kxkbrc", ".config/kxkbrc", kxkbrc),
        (
            "xfconf",
            ".config/xfce4/xfconf/xfce-perchannel-xml/keyboard-layout.xml",
            xfconf,
        ),
        ("sway", ".config/sway/config", |t| wm_config(t, "xkb_layout", "xkb_variant")),
        ("hyprland", ".config/hypr/hyprland.conf", |t| {
            wm_config(t, "kb_layout", "kb_variant")
        }),
        (
            "cosmic",
            ".config/cosmic/com.system76.CosmicComp/v1/xkb_config",
            cosmic,
        ),
    ];
    let mut seen: Vec<(String, Vec<Xkb>)> = Vec::new();
    let mut add = |source: &str, l: Vec<Xkb>| {
        let mut d: Vec<Xkb> = Vec::new();
        for x in l {
            if !d.contains(&x) {
                d.push(x);
            }
        }
        if !d.is_empty() && !seen.iter().any(|(s, x)| s == source && *x == d) {
            seen.push((source.to_string(), d));
        }
    };
    for h in homes(sys) {
        for (source, rel, read) in FILES {
            if let Some(t) = small(sys, &format!("{h}/{rel}")) {
                add(source, read(&t));
            }
        }
        let db = format!("{h}/.config/dconf/user");
        if sys.file_size(&db).is_some_and(|s| s <= DCONF_MAX) {
            if let Some(b) = sys.read_bytes(&db) {
                add("dconf", dconf(&b));
            }
        }
    }
    seen.into_iter()
        .map(|(source, l)| {
            Obj::new()
                .set("source", source)
                .set("layouts", l.into_iter().map(xkb_obj).collect::<Vec<_>>())
                .build()
        })
        .collect::<Vec<_>>()
        .into()
}

fn xkb_obj(x: Xkb) -> Value {
    Obj::new().set("layout", x.0).set("variant", x.1).build()
}

// ---- the section ----------------------------------------------------------------

/// The `keyboard` section of the system SYS.
pub(crate) fn json(sys: &Sys, inp: &Input<'_>) -> Value {
    let mut notes: Vec<String> = Vec::new();
    let console = match inp.fam {
        None => linux_console(sys),
        Some(f) => other_console(sys, f),
    };
    let x = xkb(sys, inp.fam);
    let xkb_first = x.as_ref().and_then(|c| first_xkb(c.layout.as_deref()?, c.variant.as_deref()));
    let console_xkb = console.native.as_deref().and_then(|n| {
        let r = to_xkb(inp.fam, n);
        if r.is_none() {
            notes.push(format!("the console keymap {n} isn't in bko-holt's table"));
        }
        r
    });
    let canonical = match (&xkb_first, &console_xkb) {
        (Some(k), _) => Some((k.clone(), "xkb")),
        (None, Some((k, note))) => {
            notes.extend(note.clone());
            Some((k.clone(), "console"))
        }
        (None, None) => None,
    };
    let p = boot_prompt(sys, inp, &console, xkb_first.as_ref().or(console_xkb.as_ref().map(|c| &c.0)));
    if p.us_fallback == Some(true) {
        if let Some(((l, _), _)) = &canonical {
            if l != "us" {
                notes.push(format!("the start-up prompt uses US: {}", p.why));
            }
        }
    }
    if inp.fam == Some(Family::Haiku) {
        notes.push("Haiku's Key_map is binary: not read in version 1".to_string());
    }
    let desktop = if sys.keyboard_desktop() && inp.fam != Some(Family::Haiku) {
        desktop(sys)
    } else {
        Value::Null
    };
    let console_v = (console.source.is_some() || console.cmdline.is_some()).then(|| {
        Obj::new()
            .set("source", console.source)
            .set("native", console.native)
            .set("cmdline", console.cmdline)
    });
    let xkb_v = x.map(|c| {
        Obj::new()
            .set("source", c.source)
            .set("model", c.model)
            .set("layout", c.layout)
            .set("variant", c.variant)
            .set("options", c.options)
    });
    Obj::new()
        .set("console", console_v)
        .set(
            "boot_prompt",
            Obj::new()
                .set("where", p.where_)
                .set("builder", p.builder)
                .set("native", p.native)
                .set("us_fallback", p.us_fallback)
                .set("why", p.why)
                .set("xkb", p.xkb.map(xkb_obj)),
        )
        .set("xkb", xkb_v)
        .set("desktop", desktop)
        .set("at_setup", Value::Null)
        .set(
            "canonical",
            canonical.map(|((l, v), from)| {
                Obj::new()
                    .set("layout", l)
                    .set("variant", v)
                    .set("from", from)
            }),
        )
        .set("notes", notes)
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x(l: &str, v: Option<&str>) -> Option<(Xkb, Option<String>)> {
        Some(((l.to_string(), v.map(str::to_string)), None))
    }

    #[test]
    fn console_names() {
        let lin = None;
        assert_eq!(to_xkb(lin, "de-latin1-nodeadkeys"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(lin, "de-latin1"), x("de", None));
        assert_eq!(to_xkb(lin, "uk"), x("gb", None));
        assert_eq!(to_xkb(lin, "fr_CH-latin1"), x("ch", Some("fr")));
        assert_eq!(to_xkb(lin, "us"), x("us", None));
        assert_eq!(to_xkb(lin, "sv-latin1"), x("se", None));
        assert_eq!(to_xkb(lin, "zz-latin1"), None);
        let fb = Some(Family::FreeBsd);
        assert_eq!(to_xkb(fb, "de.noacc.kbd"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(fb, "uk.kbd"), x("gb", None));
        assert_eq!(to_xkb(fb, "ch.fr.acc"), x("ch", Some("fr")));
        assert_eq!(to_xkb(fb, "us.dvorak"), x("us", Some("dvorak")));
        let (k, note) = to_xkb(fb, "de.capsctrl.kbd").unwrap();
        assert_eq!(k, ("de".to_string(), None));
        assert!(note.unwrap().contains("capsctrl"));
        let df = Some(Family::DragonFly);
        assert_eq!(to_xkb(df, "german.iso"), x("de", None));
        assert_eq!(to_xkb(df, "swissfrench.iso.acc.kbd"), x("ch", Some("fr")));
        let ws = Some(Family::NetBsd);
        assert_eq!(to_xkb(ws, "de.nodead"), x("de", Some("nodeadkeys")));
        assert_eq!(to_xkb(ws, "sv.swapctrlcaps"), x("se", None));
        assert_eq!(to_xkb(Some(Family::OpenBsd), "sg"), x("ch", None));
        let il = Some(Family::Illumos);
        assert_eq!(to_xkb(il, "Swiss-German"), x("ch", None));
        assert_eq!(to_xkb(il, "US-English"), x("us", None));
        assert_eq!(to_xkb(il, "Turkish-F"), x("tr", Some("f")));
        assert_eq!(to_xkb(il, "Klingon"), None);
    }

    #[test]
    fn desktop_files() {
        assert_eq!(
            kxkbrc("[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n"),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert!(kxkbrc("[Layout]\nLayoutList=de\nUse=false\n").is_empty());
        assert_eq!(
            xfconf(r#"<property name="XkbLayout" type="string" value="fr,us"/><property name="XkbVariant" type="string" value="bepo,"/>"#),
            vec![("fr".to_string(), Some("bepo".to_string())), ("us".to_string(), None)]
        );
        assert_eq!(
            wm_config("input * {\n    xkb_layout \"de,us\"\n    xkb_variant nodeadkeys\n}\n", "xkb_layout", "xkb_variant"),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert_eq!(
            wm_config("input {\n  kb_layout = pl\n}\n", "kb_layout", "kb_variant"),
            vec![("pl".to_string(), None)]
        );
        assert_eq!(
            cosmic("(\n    rules: \"\",\n    model: \"pc104\",\n    layout: \"dk\",\n    variant: \"\",\n)"),
            vec![("dk".to_string(), None)]
        );
    }

    /// A GVDB file holding one key, as dconf writes a user database: the
    /// root table's items "/" and the key below it.
    pub(crate) fn gvdb(key: &str, value: &[u8], ty: &str) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"GVariant");
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        // root pointer, filled below
        b.extend_from_slice(&[0; 8]);
        let root_start = b.len();
        b.extend_from_slice(&0u32.to_le_bytes()); // no bloom words
        b.extend_from_slice(&1u32.to_le_bytes()); // one bucket
        b.extend_from_slice(&0u32.to_le_bytes());
        let items_at = b.len();
        b.extend_from_slice(&[0; 48]);
        let root_end = b.len();
        let k0 = b.len();
        b.extend_from_slice(b"/");
        let rest = key.trim_start_matches('/');
        let k1 = b.len();
        b.extend_from_slice(rest.as_bytes());
        let vs = b.len();
        b.extend_from_slice(value);
        b.push(0);
        b.extend_from_slice(ty.as_bytes());
        let ve = b.len();
        let item = |parent: u32, ks: usize, kl: usize, t: u8, vs: usize, ve: usize| {
            let mut i = Vec::new();
            i.extend_from_slice(&0u32.to_le_bytes());
            i.extend_from_slice(&parent.to_le_bytes());
            i.extend_from_slice(&(ks as u32).to_le_bytes());
            i.extend_from_slice(&(kl as u16).to_le_bytes());
            i.push(t);
            i.push(0);
            i.extend_from_slice(&(vs as u32).to_le_bytes());
            i.extend_from_slice(&(ve as u32).to_le_bytes());
            i
        };
        let i0 = item(u32::MAX, k0, 1, b'L', 0, 0);
        let i1 = item(0, k1, rest.len(), b'v', vs, ve);
        b[items_at..items_at + 24].copy_from_slice(&i0);
        b[items_at + 24..items_at + 48].copy_from_slice(&i1);
        b[16..20].copy_from_slice(&(root_start as u32).to_le_bytes());
        b[20..24].copy_from_slice(&(root_end as u32).to_le_bytes());
        b
    }

    /// GVariant's `a(ss)` of PAIRS, serialised.
    pub(crate) fn a_ss(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut ends = Vec::new();
        for (a, b) in pairs {
            let mut t = Vec::new();
            t.extend_from_slice(a.as_bytes());
            t.push(0);
            let e1 = t.len();
            t.extend_from_slice(b.as_bytes());
            t.push(0);
            t.push(u8::try_from(e1).unwrap());
            out.extend_from_slice(&t);
            ends.push(out.len());
        }
        for e in ends {
            out.push(u8::try_from(e).unwrap());
        }
        out
    }

    #[test]
    fn gnome_dconf() {
        let key = "/org/gnome/desktop/input-sources/sources";
        let db = gvdb(key, &a_ss(&[("xkb", "de+nodeadkeys"), ("ibus", "mozc-jp"), ("xkb", "us")]), "a(ss)");
        assert_eq!(
            dconf(&db),
            vec![("de".to_string(), Some("nodeadkeys".to_string())), ("us".to_string(), None)]
        );
        assert!(dconf(&gvdb("/org/gnome/other", &a_ss(&[("xkb", "de")]), "a(ss)")).is_empty());
        assert!(dconf(&gvdb(key, b"x", "s")).is_empty());
        assert!(dconf(b"GVariant").is_empty());
        assert!(dconf(&[]).is_empty());
    }

    /// One platform's keyboard and time sections from a fake tree, against
    /// its golden (tests/fixtures/dump-sections-json/NAME.json, written by
    /// BKO_HOLT_JSON_GOLDEN=bless): a document holt_schema.py checks as a
    /// `bko-holt` dump.
    fn golden(name: &str, sys: &Sys, fam: Option<Family>, generator: Option<&str>, storage: &str) {
        let storage = crate::json::parse(storage).unwrap();
        let kb = json(
            sys,
            &Input {
                fam,
                generator,
                storage: &storage,
            },
        );
        let time = crate::tz::json(sys, fam, "2026-11-22T01:00:00Z");
        let doc = Obj::new()
            .set("format", crate::report::FORMAT)
            .set("schema", crate::report::SCHEMA)
            .set("platform", name)
            .set("keyboard", kb)
            .set("time", time)
            .build();
        crate::testutil::golden_json("dump-sections-json", name, &doc);
    }

    fn sys_of(t: &crate::testutil::Tree) -> Sys {
        Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true)
    }

    const CET: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
    const LUKS: &str = r#"{"crypttab": [], "disks": [{"partitions": [{"content": {"type": "crypto_LUKS"}}]}]}"#;
    const PLAIN: &str = r#"{"crypttab": [], "disks": []}"#;

    #[test]
    fn platforms_linux() {
        use crate::testutil::Tree;
        let tz = crate::tz::tzif_fixture;
        // Debian: XKB in /etc/default/keyboard, initramfs-tools without
        // KEYMAP=y, a crypttab entry, the zone by its link.
        let t = Tree::new("kb-debian");
        t.file("/etc/default/keyboard", "XKBMODEL=\"pc105\"\nXKBLAYOUT=\"de\"\nXKBVARIANT=\"nodeadkeys\"\nXKBOPTIONS=\"\"\nBACKSPACE=\"guess\"\n")
            .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\n")
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Berlin")
            .file("/etc/timezone", "Europe/Berlin\n")
            .file("/etc/adjtime", "0.0 0 0.0\n0\nUTC\n");
        golden(
            "linux-debian",
            &sys_of(&t),
            None,
            Some("initramfs-tools"),
            r#"{"crypttab": [{"name": "vda3_crypt", "key_file": null}]}"#,
        );
        // Arch: vconsole.conf's KEYMAP, mkinitcpio's keymap hook before
        // encrypt, a LUKS container, a relative link; the users' desktops
        // read (KDE's and GNOME's), no adjtime (UTC by default).
        let t = Tree::new("kb-arch");
        let db = gvdb(
            "/org/gnome/desktop/input-sources/sources",
            &a_ss(&[("xkb", "de+nodeadkeys"), ("xkb", "us")]),
            "a(ss)",
        );
        t.file("/etc/vconsole.conf", "KEYMAP=de-latin1-nodeadkeys\nFONT=eurlatgr\n")
            .file("/etc/mkinitcpio.conf", "MODULES=()\nHOOKS=(base udev autodetect microcode modconf kms keyboard keymap consolefont block encrypt filesystems fsck)\n")
            .file("/usr/share/zoneinfo/America/New_York", tz("EST5EDT,M3.2.0,M11.1.0"))
            .symlink("/etc/localtime", "../usr/share/zoneinfo/America/New_York")
            .file("/etc/passwd", "root:x:0:0::/root:/bin/bash\nada:x:1000:1000::/home/ada:/bin/bash\nbob:x:1001:1001::/home/bob:/bin/zsh\nnobody:x:65534:65534::/:/usr/bin/nologin\n")
            .file("/home/ada/.config/kxkbrc", "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n")
            .file("/home/bob/.config/kxkbrc", "[Layout]\nLayoutList=de,us\nVariantList=nodeadkeys,\nUse=true\n")
            .file("/home/bob/.config/dconf/user", &db);
        golden(
            "linux-arch",
            &sys_of(&t).with_keyboard_desktop(true),
            None,
            Some("mkinitcpio"),
            LUKS,
        );
        // Fedora: X11's 00-keyboard.conf and vconsole.conf, dracut, nothing
        // encrypted, a copied /etc/localtime found by its bytes, the clock
        // in local time.
        let t = Tree::new("kb-fedora");
        t.file("/etc/vconsole.conf", "KEYMAP=fr\n")
            .file("/etc/X11/xorg.conf.d/00-keyboard.conf", "Section \"InputClass\"\n        Identifier \"system-keyboard\"\n        MatchIsKeyboard \"on\"\n        Option \"XkbLayout\" \"fr\"\n        Option \"XkbModel\" \"pc105\"\nEndSection\n")
            .file("/usr/share/zoneinfo/zone1970.tab", "#codes\tcoordinates\tTZ\tcomments\nFR,MC\t+4852+00220\tEurope/Paris\nDE,DK,NO,SE,SJ\t+5230+01322\tEurope/Berlin\n")
            .file("/usr/share/zoneinfo/Europe/Paris", tz("CET-1CEST,M3.5.0,M10.5.0/3 "))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .file("/etc/localtime", tz(CET))
            .file("/etc/adjtime", "0.0 0 0.0\n0\nLOCAL\n");
        golden("linux-fedora", &sys_of(&t), None, Some("dracut"), PLAIN);
        // Alpine: loadkmap's map, mkinitfs's keymap feature, a link into
        // /etc/zoneinfo, OpenRC's hwclock.
        let t = Tree::new("kb-alpine");
        t.file("/etc/conf.d/loadkmap", "KEYMAP=/etc/keymap/de-latin1.bmap.gz\n")
            .file("/etc/mkinitfs/mkinitfs.conf", "features=\"ata base keymap kms mmc nvme scsi usb virtio cryptsetup ext4\"\n")
            .file("/etc/zoneinfo/Europe/Vienna", tz(CET))
            .symlink("/etc/localtime", "/etc/zoneinfo/Europe/Vienna")
            .file("/etc/conf.d/hwclock", "clock=\"local\"\nclock_hctosys=\"YES\"\n");
        golden("linux-alpine", &sys_of(&t), None, Some("mkinitfs"), LUKS);
        // GRUB's own prompt (Manjaro's LUKS1 /boot): US.
        let t = Tree::new("kb-grub");
        t.file("/etc/vconsole.conf", "KEYMAP=uk\n")
            .file("/etc/default/grub", "GRUB_ENABLE_CRYPTODISK=y\n")
            .file("/boot/grub/grub.cfg", "set timeout=5\n");
        golden("linux-grub-crypto", &sys_of(&t), None, Some("mkinitcpio"), LUKS);
    }

    #[test]
    fn platforms_others() {
        use crate::testutil::Tree;
        let tz = crate::tz::tzif_fixture;
        let t = Tree::new("kb-freebsd");
        t.file("/etc/rc.conf", "hostname=\"bsd\"\nkeymap=\"de.noacc.kbd\"\n")
            .file("/var/db/zoneinfo", "Europe/Berlin\n")
            .file("/etc/localtime", tz(CET))
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET));
        golden(
            "freebsd",
            &sys_of(&t),
            Some(Family::FreeBsd),
            None,
            r#"{"disks": [{"partitions": [{"content": {"type": "geli"}}]}]}"#,
        );
        let t = Tree::new("kb-dragonfly");
        t.file("/etc/rc.conf", "keymap=\"german.iso\"\n")
            .file("/usr/share/zoneinfo/Europe/Berlin", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Berlin")
            .file("/etc/wall_cmos_clock", "");
        golden("dragonfly", &sys_of(&t), Some(Family::DragonFly), None, PLAIN);
        let t = Tree::new("kb-netbsd");
        t.file("/etc/wscons.conf", "#encoding sv\nencoding de.nodead\n")
            .file("/usr/share/zoneinfo/Europe/Zurich", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Zurich")
            .file("/etc/rc.conf", "rtclocaltime=NO\n");
        golden("netbsd", &sys_of(&t), Some(Family::NetBsd), None, PLAIN);
        let t = Tree::new("kb-openbsd");
        t.file("/etc/kbdtype", "sg\n")
            .file("/usr/share/zoneinfo/Europe/Zurich", tz(CET))
            .symlink("/etc/localtime", "/usr/share/zoneinfo/Europe/Zurich")
            .file("/etc/sysctl.conf", "kern.utc_offset=-60\n");
        golden(
            "openbsd",
            &sys_of(&t),
            Some(Family::OpenBsd),
            None,
            r#"{"disks": [{"kind": "softraid", "softraid": {"level": "CRYPTO"}}]}"#,
        );
        let t = Tree::new("kb-illumos");
        t.file("/etc/default/init", "TZ=Europe/Berlin\nCMASK=022\n")
            .file("/usr/share/lib/zoneinfo/Europe/Berlin", tz(CET))
            .file("/etc/rtc_config", "zone_info=Europe/Berlin\nzone_lag=-3600\n");
        let sys = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default().with(
                "svcprop -p keymap/layout svc:/system/keymap:default",
                "German\n",
            )),
            true,
        );
        golden("illumos", &sys, Some(Family::Illumos), None, PLAIN);
        let t = Tree::new("kb-haiku");
        t.file(
            "/boot/home/config/settings/Time settings",
            b"HMF1\x00\x00\x00\x00CSTR\x00timezone\x00\x0e\x00\x00\x00Europe/Berlin\x00".as_slice(),
        );
        golden("haiku", &sys_of(&t), Some(Family::Haiku), None, PLAIN);
        // Nothing to read: every field null, the zone none.
        let t = Tree::new("kb-empty");
        golden("linux-empty", &sys_of(&t), None, None, PLAIN);
    }
}
