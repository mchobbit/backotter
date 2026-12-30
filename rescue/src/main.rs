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

    fn p(args: &[&str]) -> Result<Opts, String> {
        parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn options() {
        let o = p(&["--plain", "--lines", "dec", "--colour=off", "--holt", "/x/bko-holt", "--dry-run"]).unwrap();
        assert!(o.plain && o.dry_run);
        assert_eq!((o.lines, o.colour, o.holt.as_deref()), (Some(Lines::Dec), Some(false), Some("/x/bko-holt")));
        assert_eq!(o.mode, Mode::App);
        assert_eq!(p(&["--spike", "panic"]).unwrap().mode, Mode::Spike(spike::End::Panic));
        assert_eq!(p(&["--spike=panic"]).unwrap().mode, Mode::Spike(spike::End::Panic));
        assert_eq!(p(&["--spike", "linger"]).unwrap().mode, Mode::Spike(spike::End::Linger));
        assert_eq!(p(&["--spike", "--lines=ascii"]).unwrap().mode, Mode::Spike(spike::End::Quit));
        assert_eq!(p(&["--check-tty"]).unwrap().mode, Mode::CheckTty);
        assert_eq!(p(&["--save-pending"]).unwrap().mode, Mode::SavePending);
        assert!(p(&["--save-pending=yes"]).is_err());
        assert!(p(&["--save-pending", "--abi"]).is_err());
        assert_eq!(p(&["--rustic=/r"]).unwrap().rustic, "/r");
        assert!(!p(&[]).unwrap().pipe);
        assert!(!p(&["--ui", "tui", "--plain"]).unwrap().pipe);
        let o = p(&["--ui=pipe", "--dry-run", "--holt", "/h", "--rustic", "/r"]);
        if cfg!(any(target_os = "linux", target_os = "macos", target_os = "freebsd")) {
            let o = o.unwrap();
            assert!(o.pipe && o.dry_run && o.mode == Mode::App);
            assert_eq!((o.holt.as_deref(), o.rustic.as_str()), (Some("/h"), "/r"));
        } else {
            assert_eq!(o.unwrap_err(), "--ui=pipe: Linux only for now");
        }
    }

    #[test]
    fn the_pipe_takes_no_terminal_options() {
        for args in [
            &["--ui=pipe", "--plain"][..],
            &["--ui=pipe", "--lines", "dec"],
            &["--colour=off", "--ui", "pipe"],
            &["--ui=pipe", "--demo"],
            &["--ui=pipe", "--version"],
            &["--ui=pipe", "--abi"],
        ] {
            assert_eq!(p(args), Err("--ui=pipe takes only --holt, --rustic and --dry-run".to_string()), "{args:?}");
        }
        assert_eq!(p(&["--ui=gui"]), Err("--ui gui: tui or pipe".to_string()));
        assert_eq!(p(&["--ui"]), Err("--ui needs tui or pipe".to_string()));
    }

    #[test]
    fn bad_options() {
        assert!(p(&["--lines", "fancy"]).is_err());
        assert!(p(&["--lines"]).is_err());
        assert!(p(&["--colour", "maybe"]).is_err());
        assert!(p(&["--abi", "--profile"]).is_err());
        assert!(p(&["--spike=twice"]).is_err());
        assert!(p(&["-x"]).is_err());
        assert_eq!(p(&["--plain=no"]), Err("--plain takes no value".to_string()));
        assert_eq!(p(&["--dry-run=false"]), Err("--dry-run takes no value".to_string()));
        assert!(p(&["--abi=x"]).is_err());
        assert!(p(&["--check-tty=1"]).is_err());
        assert!(p(&["--help="]).is_err());
    }
}
