//! bko-rescue's command line: the restore screens (`app/`, RT11; RT12's
//! Disks onwards to come), and the hidden options for tests and checks.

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

#[derive(Debug, PartialEq, Eq)]
enum Mode {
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

/// The options that take no value: `--plain=no` is an error, not plain.
const NO_VALUE: &[&str] =
    &["--plain", "--dry-run", "--abi", "--check-tty", "--profile", "--demo", "--version", "--help", "--save-pending"];

fn parse(args: &[String]) -> Result<Opts, String> {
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
    let mut modes = 0;
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let (name, inline) = match a.split_once('=') {
            Some((n, v)) if n.starts_with("--") => (n, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = |what: &str| -> Result<String, String> {
            match inline.clone() {
                Some(v) => Ok(v),
                None => it.next().cloned().ok_or_else(|| format!("{name} needs {what}")),
            }
        };
        if inline.is_some() && NO_VALUE.contains(&name) {
            return Err(format!("{name} takes no value"));
        }
        let mut mode = |m: Mode, o: &mut Opts| {
            o.mode = m;
            modes += 1;
        };
        match name {
            "--plain" => o.plain = true,
            "--dry-run" => o.dry_run = true,
            "--lines" => {
                let v = value("utf8, dec or ascii")?;
                o.lines = Some(Lines::parse(&v).ok_or_else(|| format!("--lines {v}: utf8, dec or ascii"))?);
            }
            "--colour" | "--color" => {
                let v = value("on or off")?;
                o.colour = Some(profile::parse_colour(&v).ok_or_else(|| format!("--colour {v}: on or off"))?);
            }
            "--holt" => o.holt = Some(value("a path")?),
            "--rustic" => o.rustic = value("a path")?,
            "--ui" => {
                let v = value("tui or pipe")?;
                o.pipe = match v.as_str() {
                    "tui" => false,
                    "pipe" => true,
                    _ => return Err(format!("--ui {v}: tui or pipe")),
                };
            }
            "--abi" => mode(Mode::Abi, &mut o),
            "--check-tty" => mode(Mode::CheckTty, &mut o),
            "--profile" => mode(Mode::Profile, &mut o),
            "--demo" => mode(Mode::Demo, &mut o),
            "--version" => mode(Mode::Version, &mut o),
            "--help" | "-h" => mode(Mode::Help, &mut o),
            "--save-pending" => mode(Mode::SavePending, &mut o),
            "--spike" => {
                let word = |w: &str| match w {
                    "panic" => Some(spike::End::Panic),
                    "linger" => Some(spike::End::Linger),
                    _ => None,
                };
                let end = match inline.as_deref() {
                    Some(v) => word(v).ok_or_else(|| format!("--spike={v}: only 'panic' or 'linger'"))?,
                    None => it.next_if(|n| word(n).is_some()).and_then(|n| word(n)).unwrap_or(spike::End::Quit),
                };
                mode(Mode::Spike(end), &mut o);
            }
            _ => return Err(format!("unknown option {a}")),
        }
    }
    if modes > 1 {
        return Err("give one of --abi, --check-tty, --profile, --spike, --demo".to_string());
    }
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

/// The arguments as text; std::env::args() would panic on one that isn't.
fn utf8(args: impl Iterator<Item = std::ffi::OsString>) -> Result<Vec<String>, String> {
    args.map(|a| a.into_string().map_err(|a| format!("{}: not UTF-8 text", a.to_string_lossy()))).collect()
}

fn main() {
    let o = match utf8(std::env::args_os().skip(1)).and_then(|args| parse(&args)) {
        Ok(o) => o,
        Err(e) => {
            // The error quotes argv, which may hold anything.
            eprintln!("bko-rescue: {}\n{USAGE}", text::ascii(&e));
            std::process::exit(2);
        }
    };
    let code = match o.mode {
        Mode::Help => {
            print!("{USAGE}");
            0
        }
        Mode::Version => {
            println!("bko-rescue {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Mode::Abi => {
            for l in ffi::abi_lines() {
                println!("{l}");
            }
            0
        }
        Mode::CheckTty => {
            let (lines, ok) = tty::check_tty();
            for l in lines {
                println!("{l}");
            }
            if ok {
                0
            } else {
                1
            }
        }
        Mode::Profile => {
            let f = Facts::gather(o.plain, o.lines, o.colour);
            let p = profile::decide(&f);
            for l in profile::describe(&f, &p, tty::size()) {
                println!("{l}");
            }
            0
        }
        Mode::Spike(end) => {
            let f = Facts::gather(o.plain, o.lines, o.colour);
            let p = profile::decide(&f);
            match &p.plain {
                Some(why) => {
                    eprintln!("bko-rescue --spike needs a full-screen terminal, and this is plain mode: {why}");
                    2
                }
                None => spike::run(&p, end),
            }
        }
        Mode::Demo => {
            let f = Facts::gather(o.plain, o.lines, o.colour);
            demo::run(&profile::decide(&f), o.holt.as_deref())
        }
        Mode::SavePending => app::save_pending_now(),
        Mode::App if o.pipe => bko_rescue::pipe::run_pipe(app::Opts { holt: o.holt.clone(), rustic: o.rustic.clone(), dry_run: o.dry_run }),
        Mode::App => {
            let f = Facts::gather(o.plain, o.lines, o.colour);
            let p = profile::decide(&f);
            app::run(&p, &f, app::Opts { holt: o.holt.clone(), rustic: o.rustic.clone(), dry_run: o.dry_run })
        }
    };
    // What is still queued on the terminal goes out before the exit can
    // revoke it (tty::drain_if_leader).
    tty::drain_if_leader();
    std::process::exit(code);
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
