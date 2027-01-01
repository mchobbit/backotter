//! bko-rescue's command line: the restore on this terminal's screens (`app/`)
//! or over a pipe for bko-rescue-gui (`pipe/`), and the hidden options for
//! tests and checks.

use bko_rescue::app;
use bko_rescue::demo;
use bko_rescue::spike;
use bko_rescue::term::ffi;
use bko_rescue::term::out::Lines;
use bko_rescue::term::profile::{self, Facts};
use bko_rescue::term::tty;
use bko_rescue::text;
use bko_rescue::{eprintln, print, println};

const USAGE: &str = "\
usage: bko-rescue [--plain] [--lines utf8|dec|ascii] [--colour on|off]
                  [--holt PATH] [--rustic PATH] [--dry-run]
       bko-rescue --ui pipe [--holt PATH] [--rustic PATH] [--dry-run]
       bko-rescue --version | --help

  --plain          numbered questions, one line at a time
  --lines STYLE    box lines: utf8, dec or ascii (else BKO_RESCUE_LINES,
                   else the console's own)
  --colour on|off  colour or none (else BKO_RESCUE_COLOUR, else the console's)
  --holt PATH      the bko-holt to run (default: bko-holt on PATH)
  --rustic PATH    the rustic-bko to run (default: rustic-bko on PATH)
  --dry-run        go through the restore without writing to any disk
  --ui tui|pipe    tui: the screens on this terminal (the default); pipe:
                   the dialogs as JSON lines on stdin and stdout, for
                   bko-rescue-gui (docs/design/ui.md)
";

/// What the program is to do.
#[derive(Debug, PartialEq, Eq)]
enum Mode {
    /// The restore: no mode option was given.
    App,
    Abi,
    CheckTty,
    Profile,
    Spike(spike::End),
    Demo,
    Version,
    Help,
    /// The files waiting for the stick saved on it (docs/design/rescue-ram.md, L2).
    SavePending,
}

/// The command line, understood.
#[derive(Debug, PartialEq, Eq)]
struct Opts {
    mode: Mode,
    plain: bool,
    lines: Option<Lines>,
    colour: Option<bool>,
    /// `--holt`; None is bko-holt on PATH (and, for --demo, no fake).
    holt: Option<String>,
    rustic: String,
    dry_run: bool,
    /// `--ui=pipe`: the dialogs go to bko-rescue-gui.
    pipe: bool,
}

/// The options in `args`, or what is wrong with them: the first bad one,
/// and only then what doesn't go together.  An option given twice counts as
/// given last, but there can be only one mode.
fn parse(args: &[String]) -> Result<Opts, String> {
    // autorewritten
    let mut o = Opts {
        mode: Mode::App,
        plain: false,
        lines: None,
        colour: None,
        holt: None,
        rustic: "rustic-bko".to_string(),
        dry_run: false,
        pipe: false,
    };
    // Every mode option given, repeats too: more than one is an error.
    let mut modes = Vec::new();
    let mut rest = args.iter().map(String::as_str).peekable();
    while let Some(arg) = rest.next() {
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            _ => (arg, None),
        };
        // What follows the `=`, else the next argument, whatever it looks like.
        let mut value = |what: &str| inline.or_else(|| rest.next()).ok_or_else(|| format!("{name} needs {what}"));
        match name {
            "--lines" => {
                let v = value("utf8, dec or ascii")?;
                o.lines = Some(Lines::parse(v).ok_or_else(|| format!("--lines {v}: utf8, dec or ascii"))?);
            }
            "--colour" | "--color" => {
                let v = value("on or off")?;
                o.colour = Some(profile::parse_colour(v).ok_or_else(|| format!("--colour {v}: on or off"))?);
            }
            "--holt" => o.holt = Some(value("a path")?.to_string()),
            "--rustic" => o.rustic = value("a path")?.to_string(),
            "--ui" => {
                o.pipe = match value("tui or pipe")? {
                    "tui" => false,
                    "pipe" => true,
                    v => return Err(format!("--ui {v}: tui or pipe")),
                }
            }
            "--spike" => {
                let end = match inline {
                    Some(v) => spike_end(v).ok_or_else(|| format!("--spike={v}: only 'panic' or 'linger'"))?,
                    // Its word may be left out, so another argument is left alone.
                    None => rest.next_if_map(|next| spike_end(next).ok_or(next)).unwrap_or(spike::End::Quit),
                };
                modes.push(Mode::Spike(end));
            }
            // The options that take no value.
            _ => {
                match name {
                    "--plain" => o.plain = true,
                    "--dry-run" => o.dry_run = true,
                    "--abi" => modes.push(Mode::Abi),
                    "--check-tty" => modes.push(Mode::CheckTty),
                    "--profile" => modes.push(Mode::Profile),
                    "--demo" => modes.push(Mode::Demo),
                    "--version" => modes.push(Mode::Version),
                    "--help" | "-h" => modes.push(Mode::Help),
                    "--save-pending" => modes.push(Mode::SavePending),
                    _ => return Err(format!("unknown option {arg}")),
                }
                // `--plain=no` is an error, not plain: `o` is dropped.
                if inline.is_some() {
                    return Err(format!("{name} takes no value"));
                }
            }
        }
    }
    if modes.len() > 1 {
        return Err("give one of --abi, --check-tty, --profile, --spike, --demo".to_string());
    }
    o.mode = modes.pop().unwrap_or(Mode::App);
    if o.pipe {
        if o.plain || o.lines.is_some() || o.colour.is_some() || o.mode != Mode::App {
            return Err("--ui=pipe takes only --holt, --rustic and --dry-run".to_string());
        }
        // macOS builds it for development only; FreeBSD for the BSD port
        // of bko-rescue-gui (rescue-gui/bsd-test.sh runs it there).
        if !cfg!(any(target_os = "linux", target_os = "macos", target_os = "freebsd")) {
            return Err("--ui=pipe: Linux only for now".to_string());
        }
    }
    Ok(o)
}

/// The end that `--spike`'s word asks for.
fn spike_end(word: &str) -> Option<spike::End> {
    match word {
        "panic" => Some(spike::End::Panic),
        "linger" => Some(spike::End::Linger),
        _ => None,
    }
}

/// The arguments as text; std::env::args() would panic on one that isn't.
fn utf8(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Vec<String>, String> {
    args.map(|a| a.into_string().map_err(|a| format!("{}: not UTF-8 text", a.to_string_lossy()))).collect()
}

/// Read the arguments, do what they ask for, and exit with its status; with
/// 2 when they are wrong.
fn main() {
    // autorewritten
    let o = match utf8(std::env::args_os().skip(1)).and_then(|args| parse(&args)) {
        Ok(o) => o,
        Err(e) => {
            // The error quotes argv, which may hold anything.
            eprintln!("bko-rescue: {}\n{USAGE}", text::ascii(&e));
            std::process::exit(2);
        }
    };
    let code = run(o);
    // What is still queued on the terminal goes out before the exit can
    // revoke it (tty::drain_if_leader).
    tty::drain_if_leader();
    std::process::exit(code);
}

/// Do what the options ask for.  The exit status.
fn run(o: Opts) -> i32 {
    // autorewritten
    match o.mode {
        Mode::Help => {
            print!("{USAGE}");
            0
        }
        Mode::Version => {
            println!("bko-rescue {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Mode::Abi => {
            print_lines(ffi::abi_lines());
            0
        }
        Mode::CheckTty => {
            let (lines, ok) = tty::check_tty();
            print_lines(lines);
            i32::from(!ok)
        }
        Mode::Profile => {
            let (facts, profile) = console(&o);
            print_lines(profile::describe(&facts, &profile, tty::size()));
            0
        }
        Mode::Spike(end) => {
            let (_, profile) = console(&o);
            if let Some(why) = &profile.plain {
                eprintln!("bko-rescue --spike needs a full-screen terminal, and this is plain mode: {why}");
                return 2;
            }
            spike::run(&profile, end)
        }
        Mode::Demo => {
            let (_, profile) = console(&o);
            demo::run(&profile, o.holt.as_deref())
        }
        Mode::SavePending => app::save_pending_now(),
        // `console` reads the terminal, and the pipe has none.
        Mode::App if o.pipe => bko_rescue::pipe::run_pipe(app_opts(o)),
        Mode::App => {
            let (facts, profile) = console(&o);
            app::run(&profile, &facts, app_opts(o))
        }
    }
}

/// This console, the options' overrides counted in, and what it gets.
fn console(o: &Opts) -> (Facts, profile::Profile) {
    let facts = Facts::gather(o.plain, o.lines, o.colour);
    let profile = profile::decide(&facts);
    (facts, profile)
}

/// The options that are the restore's own.
fn app_opts(o: Opts) -> app::Opts {
    app::Opts { holt: o.holt, rustic: o.rustic, dry_run: o.dry_run }
}

/// Each of `lines` on standard output.
fn print_lines(lines: Vec<String>) {
    for l in lines {
        println!("{l}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_rescue::spike::End;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt as _;

    /// Every mode option; `--spike` without its word.
    const MODES: [(&str, Mode); 9] = [
        ("--abi", Mode::Abi),
        ("--check-tty", Mode::CheckTty),
        ("--profile", Mode::Profile),
        ("--spike", Mode::Spike(End::Quit)),
        ("--demo", Mode::Demo),
        ("--version", Mode::Version),
        ("--help", Mode::Help),
        ("-h", Mode::Help),
        ("--save-pending", Mode::SavePending),
    ];

    const ONE_MODE: &str = "give one of --abi, --check-tty, --profile, --spike, --demo";
    const PIPE_TAKES: &str = "--ui=pipe takes only --holt, --rustic and --dry-run";

    /// `parse`, as `main` calls it.
    fn p(args: &[&str]) -> Result<Opts, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    /// What no option at all gives.
    fn none() -> Opts {
        Opts {
            mode: Mode::App,
            plain: false,
            lines: None,
            colour: None,
            holt: None,
            rustic: "rustic-bko".to_string(),
            dry_run: false,
            pipe: false,
        }
    }

    /// Only a mode's option given.
    fn mode(mode: Mode) -> Opts {
        Opts { mode, ..none() }
    }

    /// Each command line of `cases` is refused, in these words.
    #[track_caller]
    fn refused(cases: &[(&[&str], &str)]) {
        for (args, why) in cases {
            assert_eq!(p(args), Err(why.to_string()), "{args:?}");
        }
    }

    // ---- What is taken ----

    #[test]
    fn each_option_sets_its_own_field_and_no_other() {
        assert_eq!(p(&[]), Ok(none()));
        assert_eq!(p(&["--plain"]), Ok(Opts { plain: true, ..none() }));
        assert_eq!(p(&["--dry-run"]), Ok(Opts { dry_run: true, ..none() }));
        // The words in another spelling too: `Lines::parse` and
        // `parse_colour` say what they mean.
        for (word, lines) in [("utf8", Lines::Utf8), ("UTF-8", Lines::Utf8), ("dec", Lines::Dec), ("ascii", Lines::Ascii)] {
            assert_eq!(p(&["--lines", word]), Ok(Opts { lines: Some(lines), ..none() }), "{word}");
        }
        for (word, on) in [("on", true), ("off", false), ("Yes", true), ("0", false)] {
            for name in ["--colour", "--color"] {
                assert_eq!(p(&[name, word]), Ok(Opts { colour: Some(on), ..none() }), "{name} {word}");
            }
        }
        assert_eq!(p(&["--holt", "/h"]), Ok(Opts { holt: Some("/h".to_string()), ..none() }));
        assert_eq!(p(&["--rustic", "/r"]), Ok(Opts { rustic: "/r".to_string(), ..none() }));
        assert_eq!(p(&["--ui", "tui"]), Ok(none()));
    }

    #[test]
    fn each_mode_has_its_option() {
        for (name, want) in MODES {
            assert_eq!(p(&[name]), Ok(mode(want)), "{name}");
        }
    }

    #[test]
    fn options_add_up_in_any_order() {
        let all = Opts {
            mode: Mode::Demo,
            plain: true,
            lines: Some(Lines::Dec),
            colour: Some(false),
            holt: Some("/h".to_string()),
            rustic: "/r".to_string(),
            dry_run: true,
            pipe: false,
        };
        let mut args = vec!["--plain", "--lines=dec", "--colour=off", "--holt=/h", "--rustic=/r", "--dry-run", "--demo"];
        for _ in 0..args.len() {
            assert_eq!(p(&args).as_ref(), Ok(&all), "{args:?}");
            args.rotate_left(1);
        }
    }

    #[test]
    fn a_value_is_inline_or_the_next_argument() {
        let holt = |v: &str| Ok(Opts { holt: Some(v.to_string()), ..none() });
        assert_eq!(p(&["--holt=/h"]), holt("/h"));
        assert_eq!(p(&["--holt=/a=b"]), holt("/a=b"), "split at the first = only");
        assert_eq!(p(&["--holt= /h "]), holt(" /h "), "as it is");
        assert_eq!(p(&["--holt="]), holt(""), "empty is a value");
        assert_eq!(p(&["--holt=", "--plain"]), Ok(Opts { plain: true, ..holt("").unwrap() }), "and the next isn't taken for it");
        assert_eq!(p(&["--holt", ""]), holt(""));
        assert_eq!(p(&["--holt", "--plain"]), holt("--plain"), "a value may look like an option");
        assert_eq!(p(&["--holt", "a=b"]), holt("a=b"));
        assert_eq!(p(&["--rustic", "--rustic=/r"]), Ok(Opts { rustic: "--rustic=/r".to_string(), ..none() }));
        assert_eq!(p(&["--lines=ascii", "--color=on"]), Ok(Opts { lines: Some(Lines::Ascii), colour: Some(true), ..none() }));
    }

    #[test]
    fn the_last_of_two_counts() {
        assert_eq!(p(&["--lines", "dec", "--lines=ascii"]), Ok(Opts { lines: Some(Lines::Ascii), ..none() }));
        assert_eq!(p(&["--colour", "off", "--color", "on"]), Ok(Opts { colour: Some(true), ..none() }));
        assert_eq!(p(&["--holt=/1", "--holt=/2"]), Ok(Opts { holt: Some("/2".to_string()), ..none() }));
        assert_eq!(p(&["--rustic=/1", "--rustic=/2"]), Ok(Opts { rustic: "/2".to_string(), ..none() }));
        assert_eq!(p(&["--plain", "--plain", "--dry-run", "--dry-run"]), Ok(Opts { plain: true, dry_run: true, ..none() }));
        assert_eq!(p(&["--ui=pipe", "--ui=tui", "--plain"]), Ok(Opts { plain: true, ..none() }));
        refused(&[(&["--ui=tui", "--ui=pipe", "--plain"], PIPE_TAKES)]);
    }

    #[test]
    fn the_spike_takes_only_its_own_words() {
        assert_eq!(p(&["--spike", "panic"]), Ok(mode(Mode::Spike(End::Panic))));
        assert_eq!(p(&["--spike", "linger"]), Ok(mode(Mode::Spike(End::Linger))));
        assert_eq!(p(&["--spike=panic"]), Ok(mode(Mode::Spike(End::Panic))));
        assert_eq!(p(&["--spike=linger"]), Ok(mode(Mode::Spike(End::Linger))));
        // Any other argument is one of its own.
        assert_eq!(p(&["--spike", "--plain"]), Ok(Opts { plain: true, ..mode(Mode::Spike(End::Quit)) }));
        refused(&[
            (&["--spike", "quit"], "unknown option quit"),
            (&["--spike", "PANIC"], "unknown option PANIC"),
            (&["--spike", "panic", "linger"], "unknown option linger"),
            (&["--spike=panic", "panic"], "unknown option panic"),
            (&["--spike=quit"], "--spike=quit: only 'panic' or 'linger'"),
            (&["--spike=", "panic"], "--spike=: only 'panic' or 'linger'"),
        ]);
    }

    // ---- What is refused, and in which words ----

    #[test]
    fn a_missing_value() {
        refused(&[
            (&["--lines"], "--lines needs utf8, dec or ascii"),
            (&["--colour"], "--colour needs on or off"),
            (&["--color"], "--color needs on or off"),
            (&["--holt"], "--holt needs a path"),
            (&["--rustic"], "--rustic needs a path"),
            (&["--ui"], "--ui needs tui or pipe"),
            (&["--plain", "--holt"], "--holt needs a path"),
        ]);
    }

    #[test]
    fn a_wrong_value() {
        refused(&[
            (&["--lines", "fancy"], "--lines fancy: utf8, dec or ascii"),
            (&["--lines="], "--lines : utf8, dec or ascii"),
            (&["--lines", "--plain"], "--lines --plain: utf8, dec or ascii"),
            (&["--colour=maybe"], "--colour maybe: on or off"),
            (&["--color=maybe"], "--colour maybe: on or off"),
            (&["--ui", "gui"], "--ui gui: tui or pipe"),
            (&["--ui=PIPE"], "--ui PIPE: tui or pipe"),
            (&["--ui="], "--ui : tui or pipe"),
        ]);
    }

    #[test]
    fn a_value_where_none_goes() {
        let modes = MODES.map(|(name, _)| name).into_iter().filter(|name| !matches!(*name, "--spike" | "-h"));
        for name in modes.chain(["--plain", "--dry-run"]) {
            for value in ["", "no", "a=b"] {
                assert_eq!(p(&[&format!("{name}={value}")]), Err(format!("{name} takes no value")), "{value:?}");
            }
            // The word after it is an argument of its own.
            refused(&[(&[name, "no"], "unknown option no")]);
        }
    }

    #[test]
    fn an_unknown_option_is_named_whole() {
        for arg in
            ["-x", "--bogus", "--bogus=1", "plain", "-h=1", "-help", "--plai", "--Plain", "--plain ", "", "-", "--", "--=x"]
        {
            assert_eq!(p(&[arg]), Err(format!("unknown option {arg}")));
        }
    }

    #[test]
    fn only_one_mode() {
        for (a, _) in MODES {
            for (b, _) in MODES {
                refused(&[(&[a, b], ONE_MODE), (&[a, "--plain", b, a], ONE_MODE)]);
            }
        }
    }

    #[test]
    fn the_first_fault_is_told() {
        refused(&[
            (&["--lines=x", "--bogus"], "--lines x: utf8, dec or ascii"),
            (&["--bogus", "--lines=x"], "unknown option --bogus"),
            (&["--plain=no", "--holt"], "--plain takes no value"),
            // Each option on its own comes before what doesn't go together.
            (&["--abi", "--profile", "--bogus"], "unknown option --bogus"),
            (&["--ui=pipe", "--plain", "--holt"], "--holt needs a path"),
            (&["--ui=pipe", "--abi", "--profile"], ONE_MODE),
        ]);
    }

    // ---- --ui=pipe ----

    #[test]
    fn the_pipe_only_where_the_gui_is() {
        let (holt, rustic) = (Some("/h".to_string()), "/r".to_string());
        for (args, want) in [
            (&["--ui", "pipe"][..], Opts { pipe: true, ..none() }),
            (
                &["--ui=pipe", "--dry-run", "--holt", "/h", "--rustic", "/r"],
                Opts { holt, rustic, dry_run: true, pipe: true, ..none() },
            ),
        ] {
            if cfg!(any(target_os = "linux", target_os = "macos", target_os = "freebsd")) {
                assert_eq!(p(args), Ok(want), "{args:?}");
            } else {
                refused(&[(args, "--ui=pipe: Linux only for now")]);
            }
        }
    }

    /// Said on every system, also where there is no pipe.
    #[test]
    fn the_pipe_takes_no_terminal_options() {
        for other in MODES.map(|(name, _)| name).into_iter().chain(["--plain", "--lines=utf8", "--colour=on", "--colour=off"]) {
            refused(&[(&["--ui=pipe", other], PIPE_TAKES), (&[other, "--ui=pipe"], PIPE_TAKES)]);
        }
    }

    // ---- The help ----

    #[test]
    fn the_help_has_the_users_options_and_fits_the_console() {
        assert!(USAGE.starts_with("usage: bko-rescue [--plain]") && USAGE.ends_with(")\n"), "{USAGE}");
        for l in USAGE.lines() {
            assert!(l.len() < 80 && l.chars().all(|c| matches!(c, ' '..='~')), "{l:?}");
        }
        let (synopsis, table) = USAGE.split_once("\n\n").unwrap();
        assert!(synopsis.contains(" --ui pipe [--holt PATH] [--rustic PATH] [--dry-run]\n"), "{synopsis}");
        // Every option in it is known, and no hidden one is there.
        let mut named: Vec<&str> =
            USAGE.split(|c: char| !c.is_ascii_lowercase() && c != '-').filter(|w| w.starts_with("--")).collect();
        named.sort();
        named.dedup();
        assert_eq!(named, ["--colour", "--dry-run", "--help", "--holt", "--lines", "--plain", "--rustic", "--ui", "--version"]);
        for name in named {
            assert!(synopsis.contains(name), "{name}: not in the synopsis");
            // What explains itself needs no line of its own.
            let row = table.lines().any(|l| l.trim_start().split(' ').next() == Some(name));
            assert_eq!(row, !matches!(name, "--help" | "--version"), "{name}: its line in the table");
        }
    }

    /// Each `[...]` of the synopsis with each value it offers.
    #[test]
    fn what_the_help_offers_is_taken() {
        let offers: Vec<&str> = USAGE.split('[').skip(1).map(|rest| rest.split(']').next().unwrap()).collect();
        assert!(offers.contains(&"--lines utf8|dec|ascii") && offers.contains(&"--colour on|off"), "{offers:?}");
        for offer in offers {
            match offer.split_once(' ') {
                None => assert!(p(&[offer]).is_ok(), "{offer}"),
                Some((name, values)) => values.split('|').for_each(|v| assert!(p(&[name, v]).is_ok(), "{name} {v}")),
            }
        }
        assert!(USAGE.contains(&format!("(default: {} on PATH)", none().rustic)), "{USAGE}");
        // The promise that somebody with one good disk goes by.
        assert!(USAGE.contains("\n  --dry-run        go through the restore without writing to any disk\n"), "{USAGE}");
    }

    // ---- The arguments as text ----

    #[test]
    fn arguments_as_text() {
        let utf8_of = |args: &[&[u8]]| utf8(args.iter().map(|a| OsString::from_vec(a.to_vec())));
        assert_eq!(utf8_of(&[]), Ok(vec![]));
        let odd_but_text = ["--holt", "", "/mnt/B\u{fc}ro", "\u{1b}[31m\n"];
        assert_eq!(utf8_of(&odd_but_text.map(str::as_bytes)), Ok(odd_but_text.map(String::from).to_vec()));
        // The first that isn't text is named, as well as it can be.
        assert_eq!(utf8_of(&[b"--holt", b"/B\xfcro", b"\xff"]), Err("/B\u{fffd}ro: not UTF-8 text".to_string()));
    }
}
