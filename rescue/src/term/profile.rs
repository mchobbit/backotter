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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autorewritten
    let none = "(none)";
    let terminal = |yes: bool| if yes { "terminal" } else { "not a terminal" };

    let speed = match f.baud {
        Some(b) => format!("{b} baud"),
        None => "(unknown)".to_string(),
    };
    let locale = f
        .locale
        .as_ref()
        .map(|(name, value)| format!("{name}={value}"));
    let assumed = if size.assumed {
        " (0x0 or unknown, taken as 80x24)"
    } else {
        ""
    };
    let mode = match &p.plain {
        Some(why) => format!("mode plain ({why})"),
        None => "mode full-screen".to_string(),
    };
    let colour = if p.colour { "on" } else { "off" };
    let sgr = if p.caps.joined_sgr {
        "joined"
    } else {
        "one-each"
    };
    let cursor = if p.caps.hide_cursor { "hide" } else { "park" };
    let clear = if p.caps.clear { "2J" } else { "spaces" };

    let mut said = vec![
        format!("os {}", f.os.name()),
        format!("tty {}", f.tty.as_deref().unwrap_or(none)),
        format!("speed {speed}"),
        format!("term {}", f.term.as_deref().unwrap_or(none)),
        format!("locale {}", locale.as_deref().unwrap_or(none)),
        format!("stdin {}", terminal(f.stdin_tty)),
        format!("stdout {}", terminal(f.stdout_tty)),
        format!("size {}x{}{assumed}", size.cols, size.rows),
        mode,
        format!("rule {}", p.rule),
        format!("lines {} ({})", p.lines.name(), p.lines_why),
        format!("draws {}", p.draws.names()),
        format!("colour {colour} ({})", p.colour_why),
        format!("caps sgr={sgr} cursor={cursor} clear={clear}"),
        format!("esc {}ms", p.esc_ms),
        format!("refresh {}s", p.refresh_s),
    ];
    said.extend(
        f.ignored
            .iter()
            .map(|i| format!("ignored {i} (not understood)")),
    );
    // TERM, the locale, the tty's name and the ignored values come from
    // outside, and this goes to a console.
    said.into_iter().map(|line| text::ascii(&line)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TTY1: (Os, &str, &str) = (Linux, "tty1", "linux");
    const TTYS0: (Os, &str, &str) = (Linux, "ttyS0", "vt220");
    const TTYD0: (Os, &str, &str) = (DragonFly, "ttyd0", "dialup");
    const TTYC0: (Os, &str, &str) = (OpenBsd, "ttyC0", "vt220");

    const SIZE: Size = Size {
        rows: 24,
        cols: 80,
        assumed: false,
    };

    /// A console on two terminals, with nothing set but its TERM.
    fn facts((os, tty, term): (Os, &str, &str)) -> Facts {
        // autorewritten
        Facts {
            os,
            tty: Some(tty.to_string()),
            term: Some(term.to_string()),
            locale: None,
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

    fn with_lang(console: (Os, &str, &str), lang: &str) -> Facts {
        Facts {
            locale: (!lang.is_empty()).then(|| ("LANG".to_string(), lang.to_string())),
            ..facts(console)
        }
    }

    fn at_baud(console: (Os, &str, &str), baud: u32) -> Facts {
        Facts {
            baud: Some(baud),
            ..facts(console)
        }
    }

    fn with_vga(console: (Os, &str, &str), text: bool) -> Facts {
        Facts {
            vga_text: Some(text),
            ..facts(console)
        }
    }

    /// Says which console a failed comparison was about.
    #[track_caller]
    fn assert_same<T: PartialEq + std::fmt::Debug>(f: &Facts, got: T, want: T) {
        assert_eq!(got, want, "{f:?}");
    }

    // The platforms and the facts.

    #[test]
    fn the_timings() {
        assert_eq!((ESC_MS, ESC_MS_SERIAL), (100, 250));
        assert_eq!((REFRESH_S, REFRESH_S_SLOW, SLOW_BAUD), (60, 300, 19200));
    }

    #[test]
    fn the_platforms_have_rusts_names() {
        assert_eq!(Os::this().name(), std::env::consts::OS);
        let all = [
            Linux, FreeBsd, NetBsd, OpenBsd, DragonFly, Illumos, Haiku, MacOs,
        ];
        assert_eq!(
            all.map(Os::name).join(" "),
            "linux freebsd netbsd openbsd dragonfly illumos haiku macos"
        );
    }

    #[test]
    fn colour_words() {
        // autorewritten
        for on in ["on", "yes", "1", "ON", "Yes"] {
            assert_eq!(parse_colour(on), Some(true), "{on}");
        }
        for off in ["off", "no", "0", "OFF", "No"] {
            assert_eq!(parse_colour(off), Some(false), "{off}");
        }
        for neither in ["", " on", "on ", "2", "true"] {
            assert_eq!(parse_colour(neither), None, "{neither:?}");
        }
    }

    /// Only what needs no variable set: other tests run beside this one.
    #[test]
    fn the_command_line_beats_the_environment() {
        let f = Facts::gather(true, Some(Dec), Some(false));
        assert!(f.plain_flag);
        assert_eq!(f.os, Os::this());
        assert_eq!(f.lines, Some((Dec, "--lines".to_string())));
        assert_eq!(f.colour, Some((false, "--colour".to_string())));
        assert!(f.ignored.is_empty(), "{:?}", f.ignored);
        assert!(!Facts::gather(false, None, None).plain_flag);
    }

    // Which console it is.

    #[test]
    fn pseudo_terminals_by_name() {
        // autorewritten
        for (os, tty) in [
            (Linux, "pts/0"),
            (Haiku, "pts/0"),
            (MacOs, "pts/0"),
            (MacOs, "ttys0"),
            (MacOs, "ttys012"),
            (NetBsd, "ttyp0"),
            (OpenBsd, "ttyp0"),
            (OpenBsd, "ttyqa"),
            (OpenBsd, "ttyzZ"),
        ] {
            assert!(is_pty(os, tty), "{os:?} {tty}");
        }
        for (os, tty) in [
            (Linux, "pts"),
            (Linux, "ttyp0"),
            (FreeBsd, "ttyp0"),
            (DragonFly, "ttyp0"),
            (Linux, "ttys0"),
            (MacOs, "ttys"),
            (MacOs, "ttys0a"),
            (MacOs, "ttyp0"),
            (NetBsd, "ttyo0"),
            (NetBsd, "tty{0"),
            (NetBsd, "ttyE0"),
            (OpenBsd, "ttyp"),
            (OpenBsd, "ttyp00"),
            (OpenBsd, "ttyC0"),
            // Five characters, six bytes.
            (OpenBsd, "ttyp\u{e9}"),
            (OpenBsd, "tty\u{e9}"),
        ] {
            assert!(!is_pty(os, tty), "{os:?} {tty}");
        }
    }

    /// Every console RT3 saw, and names just beside theirs.
    #[test]
    fn lines_and_colour_of_each_console() {
        // autorewritten
        let cases = [
            (Linux, "tty1", "linux", "", Utf8, true),
            (Linux, "tty63", "linux", "", Utf8, true),
            (Linux, "tty0", "linux", "", Ascii, false),
            (Linux, "tty64", "linux", "", Ascii, false),
            (Linux, "ttyS0", "vt220", "", Ascii, false),
            (Linux, "ttyAMA0", "vt220", "", Ascii, false),
            (Linux, "hvc0", "vt220", "", Ascii, false),
            (Linux, "pts/0", "xterm-256color", "C.UTF-8", Utf8, true),
            (Linux, "pts/0", "xterm", "C", Ascii, true),
            (Linux, "pts/0", "xterm", "en_GB.utf_8", Ascii, true),
            (Linux, "pts/0", "vt100", "C", Ascii, false),
            (Linux, "pts/0", "vt102", "C", Ascii, false),
            (Linux, "pts/0", "vt220", "en_GB.utf8", Utf8, false),
            (Linux, "console", "linux", "", Ascii, false),
            (FreeBsd, "ttyv0", "xterm", "", Utf8, true),
            (FreeBsd, "ttyu0", "vt100", "", Ascii, false),
            (FreeBsd, "pts/1", "xterm", "", Ascii, true),
            (NetBsd, "ttyE0", "wsvt25", "", Dec, true),
            (NetBsd, "tty00", "vt100", "", Ascii, false),
            (NetBsd, "ttyp0", "xterm", "C.UTF-8", Utf8, true),
            (OpenBsd, "ttyC0", "vt220", "", Ascii, true),
            (OpenBsd, "tty00", "vt220", "", Ascii, false),
            (OpenBsd, "ttyp3", "vt220", "", Ascii, false),
            (DragonFly, "ttyv0", "cons25", "", Ascii, true),
            (DragonFly, "ttyd0", "dialup", "", Ascii, false),
            (Illumos, "console", "sun-color", "", Utf8, true),
            (Illumos, "consolex", "sun-color", "", Ascii, false),
            (Illumos, "vt/2", "sun-color", "", Utf8, true),
            (Illumos, "console", "vt100", "", Ascii, false),
            (Illumos, "term/a", "vt100", "", Ascii, false),
            (Illumos, "pts/2", "xterm", "en_US.UTF-8", Utf8, true),
            (Haiku, "tt/p1", "xterm-256color", "en.UTF-8", Utf8, true),
            (Haiku, "tt/p2", "xterm", "", Ascii, true),
            (Haiku, "tt/p2", "xterm", "C", Ascii, true),
            (Haiku, "tt/p2", "xterm", "C.UTF-8", Utf8, true),
            (Haiku, "tt/p0", "vt100", "en.UTF-8", Ascii, false),
            (Haiku, "pts/0", "vt100", "C.UTF-8", Ascii, false),
        ];
        for (os, tty, term, lang, lines, colour) in cases {
            let f = with_lang((os, tty, term), lang);
            let p = decide(&f);
            assert_same(&f, (p.lines, p.colour), (lines, colour));
            assert_same(&f, p.plain, None);
        }
    }

    /// Every row can be reached: none is hidden by one above it.
    #[test]
    fn every_row_is_reachable() {
        // autorewritten
        for (i, row) in TABLE.iter().enumerate() {
            let tty = match row.tty {
                TtyIs::LinuxVt => "tty2".to_string(),
                TtyIs::Prefix(starts) => format!("{}0", starts[0]),
                TtyIs::OneOr(name, _) => name.to_string(),
                TtyIs::Any => "tt/p0".to_string(),
            };
            let term = match row.term {
                TermIs::Any => "vt100".to_string(),
                TermIs::Prefix(start) => format!("{start}-x"),
            };
            let vga_text = (row.mode == ModeIs::VgaText).then_some(true);
            let first = TABLE
                .iter()
                .position(|r| r.matches(row.os, &tty, &term, vga_text));
            assert_eq!(first, Some(i), "{}: {tty} {term}", row.what);
        }
    }

    /// OpenBSD's wscons by the display type: DEC on VGA text, ASCII on a
    /// framebuffer or when the type can't be read.
    #[test]
    fn openbsd_wscons_by_its_display() {
        // autorewritten
        for (f, lines, draws) in [
            (with_vga(TTYC0, true), Dec, LineSet::NO_UTF8),
            (with_vga(TTYC0, false), Ascii, LineSet::ASCII),
            (facts(TTYC0), Ascii, LineSet::ASCII),
            // The serial line and ssh don't care.
            (
                with_vga((OpenBsd, "tty00", "vt220"), true),
                Ascii,
                LineSet::ALL,
            ),
            (
                with_vga((OpenBsd, "ttyp0", "vt220"), true),
                Ascii,
                LineSet::ALL,
            ),
        ] {
            let p = decide(&f);
            assert_same(&f, (p.lines, p.draws), (lines, draws));
        }
        assert!(decide(&facts(TTYC0)).colour);
        assert!(decide(&with_vga(TTYC0, false)).colour);
    }

    // What it gets.

    /// What `L` may cycle through on each console.
    #[test]
    fn the_styles_each_console_draws() {
        // autorewritten
        for (console, lang, draws) in [
            (TTY1, "", LineSet::NO_DEC),
            (TTYS0, "", LineSet::ALL),
            ((Linux, "pts/0", "xterm"), "C.UTF-8", LineSet::ALL),
            ((FreeBsd, "ttyv0", "xterm"), "", LineSet::ALL),
            ((NetBsd, "ttyE0", "wsvt25"), "", LineSet::NO_UTF8),
            ((DragonFly, "ttyv0", "cons25"), "", LineSet::ASCII),
            ((Illumos, "console", "sun-color"), "", LineSet::NO_DEC),
            ((Haiku, "tt/p1", "xterm"), "en.UTF-8", LineSet::ALL),
            // The locale takes only the lines, not what may be tried.
            ((Haiku, "tt/p1", "xterm"), "C", LineSet::ALL),
            ((Haiku, "tt/p0", "vt100"), "", LineSet::ALL),
            ((Linux, "console", "linux"), "", LineSet::ALL),
        ] {
            let f = with_lang(console, lang);
            assert_same(&f, decide(&f).draws, draws);
        }
    }

    /// RT3: syscons prints `?25l`, genfb leaves the hidden cursor's image
    /// behind, so both park it; both take joined SGR and ESC [ 2 J.  tem
    /// takes everything.
    #[test]
    fn syscons_and_wscons_park_the_cursor() {
        // autorewritten
        let parked = Caps {
            joined_sgr: true,
            hide_cursor: false,
            clear: true,
        };
        for (f, caps) in [
            (facts((DragonFly, "ttyv0", "cons25")), parked),
            (facts((NetBsd, "ttyE0", "wsvt25")), parked),
            (facts((Illumos, "console", "sun-color")), Caps::ALL),
            (with_vga(TTYC0, true), Caps::ALL),
            (facts(TTY1), Caps::ALL),
            (facts(TTYS0), Caps::ALL),
            (facts((Linux, "pts/0", "xterm")), Caps::ALL),
            (facts((Linux, "console", "linux")), Caps::ALL),
        ] {
            assert_same(&f, decide(&f).caps, caps);
        }
        // No row of the table gets every fallback any more.
        assert!(TABLE.iter().all(|r| r.caps != Caps::NONE));
    }

    #[test]
    fn only_serial_lines_wait_longer_for_esc() {
        // autorewritten
        for (console, esc_ms, serial) in [
            (TTY1, ESC_MS, false),
            ((Linux, "pts/0", "xterm"), ESC_MS, false),
            (TTYS0, ESC_MS_SERIAL, true),
            ((Linux, "ttyAMA0", "vt220"), ESC_MS_SERIAL, true),
            ((Linux, "ttyUSB0", "vt220"), ESC_MS_SERIAL, true),
            ((Linux, "hvc0", "vt220"), ESC_MS_SERIAL, true),
            ((FreeBsd, "ttyu0", "vt100"), ESC_MS_SERIAL, true),
            ((NetBsd, "tty00", "vt100"), ESC_MS_SERIAL, true),
            ((OpenBsd, "tty00", "vt220"), ESC_MS_SERIAL, true),
            (TTYD0, ESC_MS_SERIAL, true),
            ((Illumos, "console", "vt100"), ESC_MS_SERIAL, true),
            ((Illumos, "term/a", "vt100"), ESC_MS_SERIAL, true),
            ((Haiku, "tt/p0", "vt100"), ESC_MS_SERIAL, true),
            // An unknown console may be a serial line, but isn't called one.
            ((Linux, "console", "linux"), ESC_MS_SERIAL, false),
        ] {
            let f = facts(console);
            let p = decide(&f);
            assert_same(&f, (p.esc_ms, p.serial), (esc_ms, serial));
        }
    }

    /// By the line's speed, not its name: DragonFly's ttyd0 is at 9600 on a
    /// stick from before rescue-tui.md's open question 2, and at 115200
    /// since (gettytab bko.115200).
    #[test]
    fn slow_serial_lines_redraw_less_often() {
        // autorewritten
        for (f, refresh_s) in [
            (facts(TTYS0), REFRESH_S),
            (at_baud(TTYS0, 19200), REFRESH_S_SLOW),
            (at_baud(TTYS0, 19201), REFRESH_S),
            (at_baud((OpenBsd, "tty00", "vt220"), 9600), REFRESH_S_SLOW),
            (at_baud(TTYD0, 9600), REFRESH_S_SLOW),
            (at_baud(TTYD0, 115200), REFRESH_S),
            (facts(TTYD0), REFRESH_S),
            // A slow pseudo-terminal or screen is no slow line: macOS's
            // ptys say 9600.
            (at_baud((Linux, "pts/0", "xterm"), 9600), REFRESH_S),
            (at_baud(TTY1, 9600), REFRESH_S),
            (facts(TTY1), REFRESH_S),
        ] {
            assert_same(&f, decide(&f).refresh_s, refresh_s);
        }
    }

    #[test]
    fn the_rule_in_words() {
        // autorewritten
        for (f, rule) in [
            (facts(TTY1), "the Linux VT"),
            (
                facts(TTYD0),
                "DragonFly's serial console: ttyd0, ASCII, no colour (D3)",
            ),
            (
                at_baud(TTYD0, 115200),
                "DragonFly's serial console: ttyd0 at 115200 baud, ASCII, no colour (D3)",
            ),
            (
                at_baud(TTYD0, 9600),
                "DragonFly's serial console: ttyd0 at 9600 baud, ASCII, no colour (D3), \
                 the full redraw less often",
            ),
            (
                with_lang((Haiku, "tt/p1", "xterm"), "en.UTF-8"),
                "Haiku's Terminal: the locale says UTF-8",
            ),
            (
                facts((Haiku, "tt/p1", "xterm")),
                "Haiku's Terminal: the locale says not UTF-8",
            ),
            (
                with_lang((Linux, "pts/0", "vt100"), "C.UTF-8"),
                "pts/0 is a pseudo-terminal (ssh): the locale says UTF-8, TERM has no colour",
            ),
            (
                facts((Linux, "pts/0", "xterm")),
                "pts/0 is a pseudo-terminal (ssh): the locale says not UTF-8, TERM allows colour",
            ),
            (
                facts((Linux, "console", "linux")),
                "an unknown console (console): ASCII, no colour",
            ),
            (
                Facts {
                    tty: None,
                    ..facts(TTY1)
                },
                "an unknown console (no tty): ASCII, no colour",
            ),
        ] {
            assert_same(&f, decide(&f).rule.as_str(), rule);
        }
    }

    /// Each reason in its turn: the facts have all of them, and lose the
    /// first one at a time.
    #[test]
    fn why_plain_mode() {
        // autorewritten
        let mut f = Facts {
            plain_flag: true,
            stdin_tty: false,
            stdout_tty: false,
            term: None,
            ..facts(TTY1)
        };
        let why = |f: &Facts| decide(f).plain.unwrap_or_default();
        assert_eq!(why(&f), "--plain");
        f.plain_flag = false;
        assert_eq!(why(&f), "standard input is not a terminal");
        f.stdin_tty = true;
        assert_eq!(why(&f), "standard output is not a terminal");
        f.stdout_tty = true;
        assert_eq!(why(&f), "TERM is unset");
        f.term = Some(String::new());
        assert_eq!(why(&f), "TERM is unset");
        f.term = Some("dumb".to_string());
        assert_eq!(why(&f), "TERM is dumb");
        f.term = Some("linux".to_string());
        assert_eq!(decide(&f).plain, None);
    }

    #[test]
    fn overrides_each_change_their_own_part() {
        // autorewritten
        let mut f = facts((OpenBsd, "tty00", "vt220"));
        let mut want = decide(&f);
        assert_eq!((want.lines, want.colour), (Ascii, false));

        f.lines = Some((Dec, "--lines".to_string()));
        want.lines = Dec;
        want.lines_why = "--lines".to_string();
        assert_eq!(decide(&f), want);

        f.colour = Some((true, "BKO_RESCUE_COLOUR".to_string()));
        want.colour = true;
        want.colour_why = "BKO_RESCUE_COLOUR".to_string();
        assert_eq!(decide(&f), want);
    }

    // `--profile`.

    #[test]
    fn describe_a_serial_line_of_unknown_size() {
        // autorewritten
        let f = facts(TTYS0);
        let size = Size {
            assumed: true,
            ..SIZE
        };
        assert_eq!(
            describe(&f, &decide(&f), size),
            [
                "os linux",
                "tty ttyS0",
                "speed (unknown)",
                "term vt220",
                "locale (none)",
                "stdin terminal",
                "stdout terminal",
                "size 80x24 (0x0 or unknown, taken as 80x24)",
                "mode full-screen",
                "rule a Linux serial console: ttyS0, ASCII, no colour (D3)",
                "lines ascii (the rule)",
                "draws utf8 dec ascii",
                "colour off (the rule)",
                "caps sgr=joined cursor=hide clear=2J",
                "esc 250ms",
                "refresh 60s",
            ]
        );
    }

    /// The branches that the serial line's doesn't take.
    #[test]
    fn describe_a_screen_with_everything_set() {
        // autorewritten
        let f = Facts {
            term: None,
            stdin_tty: false,
            lines: Some((Dec, "--lines".to_string())),
            colour: Some((true, "--colour".to_string())),
            ignored: vec!["A=1".to_string(), "B=2".to_string()],
            baud: Some(115200),
            ..with_lang(TTY1, "C.UTF-8")
        };
        let p = Profile {
            caps: Caps::NONE,
            ..decide(&f)
        };
        assert_eq!(
            describe(&f, &p, SIZE),
            [
                "os linux",
                "tty tty1",
                "speed 115200 baud",
                "term (none)",
                "locale LANG=C.UTF-8",
                "stdin not a terminal",
                "stdout terminal",
                "size 80x24",
                "mode plain (standard input is not a terminal)",
                "rule the Linux VT",
                "lines dec (--lines)",
                "draws utf8 ascii",
                "colour on (--colour)",
                "caps sgr=one-each cursor=park clear=spaces",
                "esc 100ms",
                "refresh 60s",
                "ignored A=1 (not understood)",
                "ignored B=2 (not understood)",
            ]
        );
    }

    #[test]
    fn describe_cleans_what_came_from_outside() {
        // autorewritten
        let console = (Linux, "pts/0\x1b]0;x\x07", "xterm\x1b[2J");
        let mut f = with_lang(console, "C.UTF-8\u{9b}\n");
        f.ignored.push("BKO_RESCUE_LINES=\x1b[31m".to_string());
        let said = describe(&f, &decide(&f), SIZE);
        let clean = |line: &String| line.chars().all(|c| c.is_ascii() && !c.is_control());
        assert!(said.iter().all(clean), "{said:?}");
        for line in [
            "tty pts/0?]0;x?",
            "term xterm?[2J",
            "locale LANG=C.UTF-8??",
            "ignored BKO_RESCUE_LINES=?[31m (not understood)",
        ] {
            assert!(said.iter().any(|l| l == line), "{line}: {said:?}");
        }
    }
}
