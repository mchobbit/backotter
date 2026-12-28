//! Which console this is, and so what it gets: plain mode or full screen,
//! the line style, colour or none, and the sequences it takes.  First
//! match wins (docs/design/rescue-tui.md, "Console profiles"):
//!
//! 1. plain mode: `--plain`, stdin or stdout not a terminal, TERM unset or
//!    `dumb`;
//! 2. overrides: `--lines`, `--colour`, or BKO_RESCUE_LINES and
//!    BKO_RESCUE_COLOUR from a launcher (each overrides only its own part);
//! 3. a pseudo-terminal on any platform but Haiku is ssh: the locale
//!    decides the lines, TERM the colour;
//! 4. the platform and the tty's name;
//! 5. anything else: ASCII, no colour.
//!
//! The table is data (`TABLE`), one row a console.  RT3's spike ran on
//! every console of the seven images under QEMU (docs/design/rescue-tui.md,
//! "What RT3 found"), and the rows are what it saw each console draw and
//! take; the Esc timeouts held there with no key split.

use super::ffi;
use super::out::{Caps, LineSet, Lines};
use super::tty::Size;
use crate::text;

use Lines::{Ascii, Dec, Utf8};
use Os::*;

/// How long a lone ESC waits for more before it is Esc, on a screen's
/// console and over ssh (RT3: no key split on any screen or ssh).
pub const ESC_MS: u64 = 100;
/// The same on a serial line, where an `ESC [ A` can arrive split (RT3:
/// none did on QEMU's lines, DragonFly's typed at 960 bytes a second).
pub const ESC_MS_SERIAL: u64 = 250;
/// A full redraw while a dialog waits, to heal kernel messages.
pub const REFRESH_S: u64 = 60;
/// The same on a serial line at SLOW_BAUD or less (9600 baud: a full
/// frame takes 3-4 s).
pub const REFRESH_S_SLOW: u64 = 300;
/// The fastest serial line that gets REFRESH_S_SLOW, by the speed the
/// line is set to, never by its name: DragonFly's ttyd0 ran 9600 baud on
/// images before rescue-tui.md's open question 2, and 115200 since.
pub const SLOW_BAUD: u32 = 19200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    FreeBsd,
    NetBsd,
    OpenBsd,
    DragonFly,
    Illumos,
    Haiku,
    /// Development only (the tests, the pty runs and `--demo` on the
    /// Mac): never a rescue platform, so no row of the table is its.
    MacOs,
}

impl Os {
    /// The platform this program was built for.
    pub fn this() -> Os {
        // autorewritten
        match ffi::OS {
            "linux" => Linux,
            "freebsd" => FreeBsd,
            "netbsd" => NetBsd,
            "openbsd" => OpenBsd,
            "dragonfly" => DragonFly,
            "illumos" => Illumos,
            "macos" => MacOs,
            // ffi.rs builds for no other.
            _ => Haiku,
        }
    }

    pub fn name(self) -> &'static str {
        // autorewritten
        match self {
            Linux => "linux",
            FreeBsd => "freebsd",
            NetBsd => "netbsd",
            OpenBsd => "openbsd",
            DragonFly => "dragonfly",
            Illumos => "illumos",
            Haiku => "haiku",
            MacOs => "macos",
        }
    }
}

/// Everything the decision reads, gathered once, so `decide` is pure.
#[derive(Clone, Debug)]
pub struct Facts {
    pub os: Os,
    /// The tty's name without `/dev/`.
    pub tty: Option<String>,
    pub term: Option<String>,
    /// The first of LC_ALL, LC_CTYPE and LANG that is set: name and value.
    pub locale: Option<(String, String)>,
    pub stdin_tty: bool,
    pub stdout_tty: bool,
    pub plain_flag: bool,
    /// An override and where it came from (`--lines`, BKO_RESCUE_LINES).
    pub lines: Option<(Lines, String)>,
    pub colour: Option<(bool, String)>,
    /// Overrides that weren't understood, said by `--profile`.
    pub ignored: Vec<String>,
    /// fd 0 is a screen in VGA text mode (true) or on a framebuffer
    /// (false), where the platform says (`ffi::vga_text`: OpenBSD).
    pub vga_text: Option<bool>,
    /// fd 0's output speed in baud, when tcgetattr tells it
    /// (`ffi::out_baud`).
    pub baud: Option<u32>,
}

/// Parse `on`/`off` for `--colour` and BKO_RESCUE_COLOUR.
pub fn parse_colour(s: &str) -> Option<bool> {
    match s.to_ascii_lowercase().as_str() {
        "on" | "yes" | "1" => Some(true),
        "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

/// A variable's value; an empty one counts as unset.
fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// A launcher's override in the variable `name`, and that name.  A value
/// `parse` doesn't understand goes to `ignored`.
fn env_override<T>(
    name: &str,
    parse: fn(&str) -> Option<T>,
    ignored: &mut Vec<String>,
) -> Option<(T, String)> {
    // autorewritten
    let value = env(name)?;
    let parsed = parse(&value);
    if parsed.is_none() {
        ignored.push(format!("{name}={value}"));
    }
    Some((parsed?, name.to_string()))
}

impl Facts {
    /// The facts of this process: fd 0's tty, the environment, and the
    /// command line's overrides (which beat the environment's).
    pub fn gather(plain: bool, lines: Option<Lines>, colour: Option<bool>) -> Facts {
        // autorewritten
        use std::io::IsTerminal;
        let mut ignored = Vec::new();
        let lines = match lines {
            Some(l) => Some((l, "--lines".to_string())),
            None => env_override("BKO_RESCUE_LINES", Lines::parse, &mut ignored),
        };
        let colour = match colour {
            Some(c) => Some((c, "--colour".to_string())),
            None => env_override("BKO_RESCUE_COLOUR", parse_colour, &mut ignored),
        };
        Facts {
            os: Os::this(),
            tty: ffi::tty_name(0),
            term: std::env::var("TERM").ok(),
            locale: ["LC_ALL", "LC_CTYPE", "LANG"]
                .into_iter()
                .find_map(|name| Some((name.to_string(), env(name)?))),
            stdin_tty: std::io::stdin().is_terminal(),
            stdout_tty: std::io::stdout().is_terminal(),
            plain_flag: plain,
            lines,
            colour,
            ignored,
            vga_text: ffi::vga_text(0),
            baud: ffi::out_baud(0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Why plain mode, when it is.
    pub plain: Option<String>,
    pub lines: Lines,
    pub colour: bool,
    pub caps: Caps,
    /// The line styles this console draws, which `L` cycles through.
    pub draws: LineSet,
    /// How long a lone ESC waits for more.
    pub esc_ms: u64,
    /// How often a waiting dialog is redrawn in full.
    pub refresh_s: u64,
    /// A serial console (by the table), whatever the overrides say.
    pub serial: bool,
    /// Which rule decided, in words.
    pub rule: String,
    pub lines_why: String,
    pub colour_why: String,
}

fn locale_utf8(f: &Facts) -> bool {
    f.locale.as_ref().is_some_and(|(_, v)| {
        let v = v.to_ascii_lowercase();
        v.contains("utf-8") || v.contains("utf8")
    })
}

/// A pseudo-terminal: `pts/N` everywhere, the old `ttyp0`-style names
/// on NetBSD and OpenBSD (OpenBSD has only those), and macOS's `ttysNNN`.
pub fn is_pty(os: Os, tty: &str) -> bool {
    // autorewritten
    if tty.starts_with("pts/") {
        return true;
    }
    match os {
        NetBsd | OpenBsd => matches!(tty.as_bytes(), [b't', b't', b'y', b'p'..=b'z', _]),
        MacOs => tty
            .strip_prefix("ttys")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())),
        _ => false,
    }
}

/// `tty1` to `tty63`; `tty0` only stands for the VT in front.
fn linux_vt(tty: &str) -> bool {
    tty.strip_prefix("tty")
        .is_some_and(|n| matches!(n.parse::<u32>(), Ok(1..=63)))
}

/// Which ttys a row is for.
#[derive(Clone, Copy, Debug)]
pub enum TtyIs {
    /// `tty1` to `tty63`.
    LinuxVt,
    /// Starts with any of these.
    Prefix(&'static [&'static str]),
    /// Exactly this, or starts with the second.
    OneOr(&'static str, &'static str),
    Any,
}

/// What TERM has to be for a row.
#[derive(Clone, Copy, Debug)]
pub enum TermIs {
    Any,
    Prefix(&'static str),
}

/// What the screen's mode has to be for a row (`Facts::vga_text`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeIs {
    Any,
    VgaText,
}

/// One console: where it is, what it gets.
#[derive(Clone, Copy, Debug)]
pub struct Row {
    pub os: Os,
    pub tty: TtyIs,
    pub term: TermIs,
    pub mode: ModeIs,
    pub serial: bool,
    /// The line style; with `by_locale`, the style when the locale says
    /// UTF-8, ASCII when it doesn't.
    pub lines: Lines,
    pub by_locale: bool,
    pub draws: LineSet,
    pub colour: bool,
    pub caps: Caps,
    pub esc_ms: u64,
    pub refresh_s: u64,
    pub what: &'static str,
}

impl Row {
    fn matches(&self, os: Os, tty: &str, term: &str, vga_text: Option<bool>) -> bool {
        // autorewritten
        let tty_ok = match self.tty {
            TtyIs::LinuxVt => linux_vt(tty),
            TtyIs::Prefix(any_of) => any_of.iter().any(|p| tty.starts_with(p)),
            TtyIs::OneOr(one, prefix) => tty == one || tty.starts_with(prefix),
            TtyIs::Any => true,
        };
        let term_ok = match self.term {
            TermIs::Any => true,
            TermIs::Prefix(p) => term.starts_with(p),
        };
        let mode_ok = match self.mode {
            ModeIs::Any => true,
            ModeIs::VgaText => vga_text == Some(true),
        };
        self.os == os && tty_ok && term_ok && mode_ok
    }
}

/// A screen: colour, and every sequence.  `lines` is the style it gets,
/// `draws` all it can draw.
const fn screen(os: Os, tty: TtyIs, lines: Lines, draws: LineSet, what: &'static str) -> Row {
    // autorewritten
    Row {
        os,
        tty,
        term: TermIs::Any,
        mode: ModeIs::Any,
        serial: false,
        lines,
        by_locale: false,
        draws,
        colour: true,
        caps: Caps::ALL,
        esc_ms: ESC_MS,
        refresh_s: REFRESH_S,
        what,
    }
}

/// A serial console: ASCII, no colour (D3), the longer Esc timeout.
const fn serial(os: Os, tty: TtyIs, what: &'static str) -> Row {
    Row {
        serial: true,
        colour: false,
        esc_ms: ESC_MS_SERIAL,
        // The far end is unknown: L may try every style.
        ..screen(os, tty, Ascii, LineSet::ALL, what)
    }
}

/// What a few screens do differently, said after their row.
impl Row {
    /// Only where TERM starts with `prefix`.
    const fn if_term(self, prefix: &'static str) -> Row {
        Row {
            term: TermIs::Prefix(prefix),
            ..self
        }
    }

    /// Only in VGA text mode: goes above the same screen's row for any
    /// mode.
    const fn if_vga_text(self) -> Row {
        Row {
            mode: ModeIs::VgaText,
            ..self
        }
    }

    /// The lines follow the locale, as ssh's do.
    const fn lines_by_locale(self) -> Row {
        Row {
            by_locale: true,
            ..self
        }
    }

    /// syscons and NetBSD's wscons: joined SGR and ESC [ 2 J are taken,
    /// but the cursor can't be hidden (syscons prints `?25l`; genfb leaves
    /// the hidden cursor's image behind), so it is parked at the focus.
    const fn cursor_parked(self) -> Row {
        Row {
            caps: Caps {
                hide_cursor: false,
                ..Caps::ALL
            },
            ..self
        }
    }
}

/// Rule 4, first match wins (docs/design/rescue-tui.md, "Console
/// profiles"), as RT3's spike found each console ("What RT3 found").
#[rustfmt::skip] // a row a line
pub const TABLE: &[Row] = &[
    // fbcon and vgacon alike: UTF-8 boxes (CP437 on VGA text); ESC ( 0 is
    // ignored in UTF-8 mode, so DEC prints letters.
    screen(Linux, TtyIs::LinuxVt, Utf8, LineSet::NO_DEC, "the Linux VT"),
    serial(Linux, TtyIs::Prefix(&["ttyS", "ttyAMA", "ttyUSB", "hvc"]), "a Linux serial console"),

    // vt(4) on VGA text and efifb: UTF-8 and DEC draw the same glyphs.
    screen(FreeBsd, TtyIs::Prefix(&["ttyv"]), Utf8, LineSet::ALL, "FreeBSD's vt(4)"),
    serial(FreeBsd, TtyIs::Prefix(&["ttyu"]), "a FreeBSD serial console"),

    // VGA text and genfb draw DEC; UTF-8 is a glyph a byte.
    screen(NetBsd, TtyIs::Prefix(&["ttyE"]), Dec, LineSet::NO_UTF8, "NetBSD's wscons (the cursor parked)")
        .cursor_parked(),
    serial(NetBsd, TtyIs::Prefix(&["tty0"]), "a NetBSD serial console"),

    // VGA text draws DEC; on a framebuffer (efifb, and inteldrm, radeondrm
    // or amdgpu on real machines: rasops) every DEC line is a '?'.
    screen(OpenBsd, TtyIs::Prefix(&["ttyC"]), Dec, LineSet::NO_UTF8, "OpenBSD's wscons on VGA text")
        .if_vga_text(),
    screen(OpenBsd, TtyIs::Prefix(&["ttyC"]), Ascii, LineSet::ASCII, "OpenBSD's wscons on a framebuffer"),
    serial(OpenBsd, TtyIs::Prefix(&["tty0"]), "an OpenBSD serial console"),

    // VGA text and the EFI framebuffer alike: UTF-8 is mojibake and DEC
    // prints letters.
    screen(DragonFly, TtyIs::Prefix(&["ttyv"]), Ascii, LineSet::ASCII, "DragonFly's syscons (the cursor parked)")
        .cursor_parked(),
    // 115200 baud (gettytab bko.115200) since rescue-tui.md's open question
    // 2, 9600 before (bko.9600): the line's speed decides the refresh.
    serial(DragonFly, TtyIs::Prefix(&["ttyd"]), "DragonFly's serial console"),

    // The screen's console has TERM sun-color; on-tty gives a serial one
    // vt100.  tem draws UTF-8 boxes on the framebuffer and on VGA text
    // (CP437 there), so one row; it has no DEC (prints "(0").
    screen(Illumos, TtyIs::OneOr("console", "vt/"), Utf8, LineSet::NO_DEC, "illumos's tem")
        .if_term("sun"),
    serial(Illumos, TtyIs::OneOr("console", "term/"), "an illumos serial console"),

    // Both of Haiku's consoles are ptys; only TERM tells them apart.  The
    // Terminal sets LC_CTYPE=en.UTF-8; an ssh session with an xterm TERM
    // matches this row too, so the locale decides, as rule 3 does.
    screen(Haiku, TtyIs::Any, Utf8, LineSet::ALL, "Haiku's Terminal")
        .if_term("xterm")
        .lines_by_locale(),
    serial(Haiku, TtyIs::Any, "Haiku's serial console (TERM not xterm)"),
];

/// Rules 3 to 5: the row that decides, made up for rules 3 and 5, and
/// the rule's words.
fn table(f: &Facts) -> (Row, String) {
    let tty = f.tty.as_deref().unwrap_or("");
    let term = f.term.as_deref().unwrap_or("");
    if f.os != Os::Haiku && is_pty(f.os, tty) {
        let utf = locale_utf8(f);
        let colour = !matches!(term, "vt100" | "vt102" | "vt220");
        let what = format!(
            "{tty} is a pseudo-terminal (ssh): the locale says {}, TERM {} colour",
            if utf { "UTF-8" } else { "not UTF-8" },
            if colour { "allows" } else { "has no" }
        );
        let row = Row {
            os: f.os,
            tty: TtyIs::Any,
            term: TermIs::Any,
            mode: ModeIs::Any,
            serial: false,
            lines: if utf { Utf8 } else { Ascii },
            by_locale: false,
            draws: LineSet::ALL,
            colour,
            caps: Caps::ALL,
            esc_ms: ESC_MS,
            refresh_s: REFRESH_S,
            what: "ssh",
        };
        return (row, what);
    }
    if let Some(row) = TABLE
        .iter()
        .find(|r| r.matches(f.os, tty, term, f.vga_text))
    {
        let mut row = *row;
        let what = if row.serial {
            // A slow line redraws less often, whichever console it is.
            let slow = f.baud.is_some_and(|b| b <= SLOW_BAUD);
            if slow {
                row.refresh_s = row.refresh_s.max(REFRESH_S_SLOW);
            }
            let at = f.baud.map(|b| format!(" at {b} baud")).unwrap_or_default();
            format!(
                "{}: {tty}{at}, ASCII, no colour (D3){}",
                row.what,
                if slow {
                    ", the full redraw less often"
                } else {
                    ""
                }
            )
        } else if row.by_locale {
            let utf = locale_utf8(f);
            if !utf {
                row.lines = Ascii;
            }
            format!(
                "{}: the locale says {}",
                row.what,
                if utf { "UTF-8" } else { "not UTF-8" }
            )
        } else {
            row.what.to_string()
        };
        return (row, what);
    }
    let row = Row {
        os: f.os,
        tty: TtyIs::Any,
        term: TermIs::Any,
        mode: ModeIs::Any,
        serial: false,
        lines: Ascii,
        by_locale: false,
        draws: LineSet::ALL,
        colour: false,
        caps: Caps::ALL,
        esc_ms: ESC_MS_SERIAL,
        refresh_s: REFRESH_S,
        what: "unknown",
    };
    let what = format!(
        "an unknown console ({}): ASCII, no colour",
        if tty.is_empty() { "no tty" } else { tty }
    );
    (row, what)
}

pub fn decide(f: &Facts) -> Profile {
    let term = f.term.as_deref().unwrap_or("");
    let plain = if f.plain_flag {
        Some("--plain".to_string())
    } else if !f.stdin_tty {
        Some("standard input is not a terminal".to_string())
    } else if !f.stdout_tty {
        Some("standard output is not a terminal".to_string())
    } else if term.is_empty() {
        Some("TERM is unset".to_string())
    } else if term == "dumb" {
        Some("TERM is dumb".to_string())
    } else {
        None
    };
    let (row, rule) = table(f);
    let (mut lines, mut colour, caps) = (row.lines, row.colour, row.caps);
    let mut lines_why = "the rule".to_string();
    let mut colour_why = "the rule".to_string();
    if let Some((l, from)) = &f.lines {
        lines = *l;
        lines_why = from.clone();
    }
    if let Some((c, from)) = &f.colour {
        colour = *c;
        colour_why = from.clone();
    }
    Profile {
        plain,
        lines,
        colour,
        caps,
        draws: row.draws,
        esc_ms: row.esc_ms,
        refresh_s: row.refresh_s,
        serial: row.serial,
        rule,
        lines_why,
        colour_why,
    }
}

/// `bko-rescue --profile`: what was decided and why, one `key value` a
/// line, for checks.sh and bug reports.
pub fn describe(f: &Facts, p: &Profile, size: Size) -> Vec<String> {
    let or_none = |o: &Option<String>| o.clone().unwrap_or_else(|| "(none)".to_string());
    let mut v = vec![
        format!("os {}", f.os.name()),
        format!("tty {}", or_none(&f.tty)),
        format!(
            "speed {}",
            f.baud
                .map_or_else(|| "(unknown)".to_string(), |b| format!("{b} baud"))
        ),
        format!("term {}", or_none(&f.term)),
        format!(
            "locale {}",
            f.locale
                .as_ref()
                .map(|(k, v)| format!("{k}={v}"))
                .unwrap_or_else(|| "(none)".into())
        ),
        format!(
            "stdin {}",
            if f.stdin_tty {
                "terminal"
            } else {
                "not a terminal"
            }
        ),
        format!(
            "stdout {}",
            if f.stdout_tty {
                "terminal"
            } else {
                "not a terminal"
            }
        ),
        if size.assumed {
            format!(
                "size {}x{} (0x0 or unknown, taken as 80x24)",
                size.cols, size.rows
            )
        } else {
            format!("size {}x{}", size.cols, size.rows)
        },
        match &p.plain {
            Some(why) => format!("mode plain ({why})"),
            None => "mode full-screen".to_string(),
        },
        format!("rule {}", p.rule),
        format!("lines {} ({})", p.lines.name(), p.lines_why),
        format!("draws {}", p.draws.names()),
        format!(
            "colour {} ({})",
            if p.colour { "on" } else { "off" },
            p.colour_why
        ),
        format!(
            "caps sgr={} cursor={} clear={}",
            if p.caps.joined_sgr {
                "joined"
            } else {
                "one-each"
            },
            if p.caps.hide_cursor { "hide" } else { "park" },
            if p.caps.clear { "2J" } else { "spaces" }
        ),
        format!("esc {}ms", p.esc_ms),
        format!("refresh {}s", p.refresh_s),
    ];
    for i in &f.ignored {
        v.push(format!("ignored {i} (not understood)"));
    }
    // TERM, the locale, the tty's name and the ignored values come from
    // outside, and this goes to a console.
    v.into_iter().map(|l| text::ascii(&l)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(os: Os, tty: &str, term: &str, lang: &str) -> Facts {
        Facts {
            os,
            tty: Some(tty.to_string()),
            term: Some(term.to_string()),
            locale: (!lang.is_empty()).then(|| ("LANG".to_string(), lang.to_string())),
            stdin_tty: true,
            stdout_tty: true,
            plain_flag: false,
            lines: None,
            colour: None,
            ignored: vec![],
            vga_text: None,
            baud: None,
        }
    }

    fn at(mut f: Facts, baud: u32) -> Facts {
        f.baud = Some(baud);
        f
    }

    fn vga(mut f: Facts, text: bool) -> Facts {
        f.vga_text = Some(text);
        f
    }

    /// The table as RT3 left it.
    #[test]
    fn the_table() {
        use Lines::*;
        let cases: &[(Os, &str, &str, &str, Lines, bool)] = &[
            (Os::Linux, "tty1", "linux", "", Utf8, true),
            (Os::Linux, "tty63", "linux", "", Utf8, true),
            (Os::Linux, "tty64", "linux", "", Ascii, false),
            (Os::Linux, "ttyS0", "vt220", "", Ascii, false),
            (Os::Linux, "ttyAMA0", "vt220", "", Ascii, false),
            (Os::Linux, "hvc0", "vt220", "", Ascii, false),
            (Os::Linux, "pts/0", "xterm-256color", "C.UTF-8", Utf8, true),
            (Os::Linux, "pts/0", "xterm", "C", Ascii, true),
            (Os::Linux, "pts/0", "vt220", "en_GB.utf8", Utf8, false),
            (Os::Linux, "console", "linux", "", Ascii, false),
            (Os::FreeBsd, "ttyv0", "xterm", "", Utf8, true),
            (Os::FreeBsd, "ttyu0", "vt100", "", Ascii, false),
            (Os::FreeBsd, "pts/1", "xterm", "", Ascii, true),
            (Os::NetBsd, "ttyE0", "wsvt25", "", Dec, true),
            (Os::NetBsd, "tty00", "vt100", "", Ascii, false),
            (Os::NetBsd, "ttyp0", "xterm", "C.UTF-8", Utf8, true),
            (Os::OpenBsd, "ttyC0", "vt220", "", Ascii, true),
            (Os::OpenBsd, "tty00", "vt220", "", Ascii, false),
            (Os::OpenBsd, "ttyp3", "vt220", "", Ascii, false),
            (Os::DragonFly, "ttyv0", "cons25", "", Ascii, true),
            (Os::DragonFly, "ttyd0", "dialup", "", Ascii, false),
            (Os::Illumos, "console", "sun-color", "", Utf8, true),
            (Os::Illumos, "vt/2", "sun-color", "", Utf8, true),
            (Os::Illumos, "console", "vt100", "", Ascii, false),
            (Os::Illumos, "term/a", "vt100", "", Ascii, false),
            (Os::Illumos, "pts/2", "xterm", "en_US.UTF-8", Utf8, true),
            (Os::Haiku, "tt/p1", "xterm-256color", "en.UTF-8", Utf8, true),
            (Os::Haiku, "tt/p2", "xterm", "", Ascii, true),
            (Os::Haiku, "tt/p2", "xterm", "C", Ascii, true),
            (Os::Haiku, "tt/p2", "xterm", "C.UTF-8", Utf8, true),
            (Os::Haiku, "tt/p0", "vt100", "en.UTF-8", Ascii, false),
            (Os::Haiku, "pts/0", "vt100", "C.UTF-8", Ascii, false),
        ];
        for &(os, tty, term, lang, lines, colour) in cases {
            let p = decide(&facts(os, tty, term, lang));
            assert_eq!(
                (p.lines, p.colour),
                (lines, colour),
                "{os:?} {tty} {term} {lang}: {}",
                p.rule
            );
            assert_eq!(p.plain, None);
        }
    }

    /// OpenBSD's wscons by the display type: DEC on VGA text, ASCII on a
    /// framebuffer or when the type can't be read.
    #[test]
    fn openbsd_wscons_by_its_display() {
        let f = facts(Os::OpenBsd, "ttyC0", "vt220", "");
        let p = decide(&vga(f.clone(), true));
        assert_eq!(
            (p.lines, p.draws),
            (Lines::Dec, LineSet::NO_UTF8),
            "{}",
            p.rule
        );
        for f in [vga(f.clone(), false), f] {
            let p = decide(&f);
            assert_eq!(
                (p.lines, p.draws, p.colour),
                (Lines::Ascii, LineSet::ASCII, true),
                "{}",
                p.rule
            );
        }
        // The serial line and ssh don't care.
        let p = decide(&vga(facts(Os::OpenBsd, "tty00", "vt220", ""), true));
        assert_eq!((p.lines, p.draws), (Lines::Ascii, LineSet::ALL));
    }

    /// What `L` may cycle through on each console.
    #[test]
    fn the_styles_each_console_draws() {
        let cases: &[(Facts, LineSet)] = &[
            (facts(Os::Linux, "tty1", "linux", ""), LineSet::NO_DEC),
            (facts(Os::Linux, "ttyS0", "vt220", ""), LineSet::ALL),
            (facts(Os::Linux, "pts/0", "xterm", "C.UTF-8"), LineSet::ALL),
            (facts(Os::FreeBsd, "ttyv0", "xterm", ""), LineSet::ALL),
            (facts(Os::NetBsd, "ttyE0", "wsvt25", ""), LineSet::NO_UTF8),
            (facts(Os::DragonFly, "ttyv0", "cons25", ""), LineSet::ASCII),
            (
                facts(Os::Illumos, "console", "sun-color", ""),
                LineSet::NO_DEC,
            ),
            (
                facts(Os::Haiku, "tt/p1", "xterm-256color", "en.UTF-8"),
                LineSet::ALL,
            ),
            (facts(Os::Haiku, "tt/p0", "vt100", ""), LineSet::ALL),
            (facts(Os::Linux, "console", "linux", ""), LineSet::ALL),
        ];
        for (f, want) in cases {
            assert_eq!(decide(f).draws, *want, "{:?} {:?}", f.os, f.tty);
        }
    }

    #[test]
    fn serial_lines_wait_longer_for_esc_and_9600_redraws_less() {
        let p = decide(&facts(Os::Linux, "ttyS0", "vt220", ""));
        assert_eq!(
            (p.esc_ms, p.refresh_s, p.serial),
            (ESC_MS_SERIAL, REFRESH_S, true)
        );
        // A stick from before rescue-tui.md's open question 2: ttyd0 at 9600.
        let p = decide(&at(facts(Os::DragonFly, "ttyd0", "dialup", ""), 9600));
        assert_eq!((p.esc_ms, p.refresh_s), (ESC_MS_SERIAL, REFRESH_S_SLOW));
        assert!(
            p.rule.contains("ttyd0 at 9600 baud") && p.rule.contains("serial console"),
            "{}",
            p.rule
        );
        // Any serial line at 19200 or less, by its speed, not its name.
        for (f, b) in [
            (facts(Os::Linux, "ttyS0", "vt220", ""), 19200),
            (facts(Os::OpenBsd, "tty00", "vt220", ""), 9600),
        ] {
            assert_eq!(decide(&at(f, b)).refresh_s, REFRESH_S_SLOW, "{b}");
        }
        assert_eq!(
            decide(&at(facts(Os::Linux, "ttyS0", "vt220", ""), 38400)).refresh_s,
            REFRESH_S
        );
        // A slow pseudo-terminal or screen is no slow line: macOS's ptys say 9600.
        assert_eq!(
            decide(&at(facts(Os::Linux, "pts/0", "xterm", "C.UTF-8"), 9600)).refresh_s,
            REFRESH_S
        );
        assert_eq!(
            decide(&at(facts(Os::Linux, "tty1", "linux", ""), 9600)).refresh_s,
            REFRESH_S
        );
        let p = decide(&facts(Os::Linux, "tty1", "linux", ""));
        assert_eq!(
            (p.esc_ms, p.refresh_s, p.serial),
            (ESC_MS, REFRESH_S, false)
        );
        let p = decide(&facts(Os::Linux, "pts/0", "xterm", "C.UTF-8"));
        assert_eq!((p.esc_ms, p.serial), (ESC_MS, false));
    }

    /// DragonFly's ttyd0 at 115200 baud (gettytab bko.115200, rescue-tui.md's
    /// open question 2), or at a speed that can't be read: the normal
    /// serial profile.
    #[test]
    fn dragonfly_ttyd0_at_115200_redraws_as_any_serial_line() {
        let f = facts(Os::DragonFly, "ttyd0", "dialup", "");
        let p = decide(&at(f.clone(), 115200));
        assert_eq!(
            (p.esc_ms, p.refresh_s, p.serial, p.lines, p.colour),
            (ESC_MS_SERIAL, REFRESH_S, true, Lines::Ascii, false)
        );
        assert!(
            p.rule.contains("ttyd0 at 115200 baud") && p.rule.contains("serial console"),
            "{}",
            p.rule
        );
        let p = decide(&f);
        assert_eq!((p.refresh_s, p.serial), (REFRESH_S, true));
        let lines = describe(
            &f,
            &p,
            Size {
                rows: 24,
                cols: 80,
                assumed: false,
            },
        );
        assert!(lines.iter().any(|l| l == "speed (unknown)"), "{lines:?}");
        let f = at(f, 115200);
        let lines = describe(
            &f,
            &decide(&f),
            Size {
                rows: 24,
                cols: 80,
                assumed: false,
            },
        );
        assert!(lines.iter().any(|l| l == "speed 115200 baud"), "{lines:?}");
    }

    /// Every row can be reached: none is hidden by one above it.
    #[test]
    fn every_row_is_reachable() {
        let sample = |r: &Row| -> (String, String) {
            let tty = match r.tty {
                TtyIs::LinuxVt => "tty2".to_string(),
                TtyIs::Prefix(ps) => format!("{}0", ps[0]),
                TtyIs::OneOr(one, _) => one.to_string(),
                TtyIs::Any => "tt/p0".to_string(),
            };
            let term = match r.term {
                TermIs::Any => "vt100".to_string(),
                TermIs::Prefix(p) => format!("{p}-x"),
            };
            (tty, term)
        };
        for (i, row) in TABLE.iter().enumerate() {
            let (tty, term) = sample(row);
            let mode = (row.mode == ModeIs::VgaText).then_some(true);
            let first = TABLE
                .iter()
                .position(|r| r.matches(row.os, &tty, &term, mode));
            assert_eq!(first, Some(i), "{}: {tty} {term}", row.what);
        }
    }

    /// RT3: syscons prints `?25l`, genfb leaves the hidden cursor's image
    /// behind, so both park it; both take joined SGR and ESC [ 2 J.  tem
    /// takes everything.
    #[test]
    fn syscons_and_wscons_park_the_cursor() {
        let park = Caps {
            joined_sgr: true,
            hide_cursor: false,
            clear: true,
        };
        assert_eq!(
            decide(&facts(Os::DragonFly, "ttyv0", "cons25", "")).caps,
            park
        );
        assert_eq!(decide(&facts(Os::NetBsd, "ttyE0", "wsvt25", "")).caps, park);
        assert_eq!(
            decide(&facts(Os::Illumos, "console", "sun-color", "")).caps,
            Caps::ALL
        );
        assert_eq!(
            decide(&vga(facts(Os::OpenBsd, "ttyC0", "vt220", ""), true)).caps,
            Caps::ALL
        );
        assert_eq!(
            decide(&facts(Os::Linux, "tty1", "linux", "")).caps,
            Caps::ALL
        );
        // No row of the table gets every fallback any more.
        assert!(TABLE.iter().all(|r| r.caps != Caps::NONE));
    }

    #[test]
    fn plain_mode_first() {
        let mut f = facts(Os::Linux, "tty1", "linux", "");
        f.plain_flag = true;
        assert_eq!(decide(&f).plain.as_deref(), Some("--plain"));
        let mut f = facts(Os::Linux, "tty1", "dumb", "");
        assert_eq!(decide(&f).plain.as_deref(), Some("TERM is dumb"));
        f.term = None;
        assert_eq!(decide(&f).plain.as_deref(), Some("TERM is unset"));
        let mut f = facts(Os::Linux, "tty1", "linux", "");
        f.stdout_tty = false;
        assert!(decide(&f).plain.is_some());
    }

    #[test]
    fn overrides_each_change_their_own_part() {
        let mut f = facts(Os::OpenBsd, "tty00", "vt220", "");
        f.lines = Some((Lines::Dec, "--lines".into()));
        let p = decide(&f);
        assert_eq!((p.lines, p.colour), (Lines::Dec, false));
        assert_eq!(p.lines_why, "--lines");
        f.colour = Some((true, "BKO_RESCUE_COLOUR".into()));
        assert!(decide(&f).colour);
    }

    #[test]
    fn describe_says_the_size_was_assumed() {
        let f = facts(Os::Linux, "ttyS0", "vt220", "");
        let p = decide(&f);
        let lines = describe(
            &f,
            &p,
            Size {
                rows: 24,
                cols: 80,
                assumed: true,
            },
        );
        assert!(lines.iter().any(|l| l.starts_with("size 80x24 (0x0")));
        assert!(lines.iter().any(|l| l == "lines ascii (the rule)"));
        assert!(lines.iter().any(|l| l == "colour off (the rule)"));
        assert!(lines.iter().any(|l| l == "draws utf8 dec ascii"));
        assert!(lines.iter().any(|l| l == "esc 250ms"));
        assert!(lines.iter().any(|l| l == "refresh 60s"));
    }

    #[test]
    fn describe_cleans_what_came_from_outside() {
        let mut f = facts(
            Os::Linux,
            "pts/0\x1b]0;x\x07",
            "xterm\x1b[2J",
            "C.UTF-8\u{9b}",
        );
        f.ignored.push("BKO_RESCUE_LINES=\x1b[31m".to_string());
        let p = decide(&f);
        let lines = describe(
            &f,
            &p,
            Size {
                rows: 24,
                cols: 80,
                assumed: false,
            },
        );
        assert!(
            lines
                .iter()
                .all(|l| l.chars().all(|c| c.is_ascii() && !c.is_control())),
            "{lines:?}"
        );
        assert!(lines.iter().any(|l| l == "term xterm?[2J"));
        assert!(
            lines
                .iter()
                .any(|l| l == "ignored BKO_RESCUE_LINES=?[31m (not understood)")
        );
    }
}
