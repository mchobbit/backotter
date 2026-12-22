//! The command line.

use crate::check;
use crate::codec::{TOOL_DIRS, Tools};
use crate::media::Media;
use crate::progress::Progress;
use crate::render::{self, Run};
use crate::report::{EXIT_BAD_ARGS, EXIT_FAILED, EXIT_OK, EXIT_REFUSED, Refusal, Report};
use crate::target::{self, Target};
use crate::unpack;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
Usage: bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--dry-run] [--json]
       bko-mondo check --media DIR [--media DIR]... [--json]

unpack restores the files of a Mondo Rescue backup into a mounted, empty tree
(--target, by default /mnt/bko-target), between `bko-holt load --through mount`
and `bko-holt load --only boot`.  check reads the whole backup and writes
nothing.

  --media DIR   a medium of the backup, mounted or copied; all of them are
                needed, in any order
  --target DIR  the tree to restore into
  --dry-run     make every check that comes before writing, then stop
  --json        one JSON document on stdout instead of text
  -h, --help    this text
  -V, --version
  --license

Exit status: 0 everything restored (check: no damage found), 1 stopped after
writing began, 2 bad arguments, 3 refused before anything was written, 4
finished, but not everything is as in the backup: the report lists each path.
";

/// In the binary, so whatever ships it ships its license too.
const LICENSE: &str = include_str!("../../LICENSE");

/// bko-holt's: who sets it wants nothing written by anything.
const NO_COMMIT_VAR: &str = "BKO_HOLT_NO_COMMIT";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Unpack,
    Check,
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    command: Command,
    media: Vec<PathBuf>,
    target: PathBuf,
    dry_run: bool,
    json: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Parsed {
    Run(Args),
    Print(String),
}

/// The exit status of `bko-mondo ARGS`.
pub fn main(args: &[OsString]) -> u8 {
    match parse(args) {
        Ok(Parsed::Print(text)) => {
            // Nobody is left to tell when stdout is gone.
            let _ = io::stdout().lock().write_all(text.as_bytes());
            EXIT_OK
        }
        Ok(Parsed::Run(mut a)) => {
            a.dry_run |= no_commit(std::env::var_os(NO_COMMIT_VAR).as_deref());
            run(&a).unwrap_or_else(|why| refused(a.json, EXIT_REFUSED, &why))
        }
        Err(text) => {
            let json = args.iter().any(|a| a == "--json");
            if !json {
                eprintln!("{USAGE}");
            }
            refused(json, EXIT_BAD_ARGS, &Refusal::new("usage", text))
        }
    }
}

/// holt's rule: empty and `0` are off.
fn no_commit(value: Option<&OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty() && v != "0")
}

fn parse(args: &[OsString]) -> Result<Parsed, String> {
    let text = |a: &OsStr| crate::entry::show(a.as_encoded_bytes());
    let mut args = args.iter();
    let command = match args.next().map(|a| (a, a.to_str())) {
        Some((_, Some("unpack"))) => Command::Unpack,
        Some((_, Some("check"))) => Command::Check,
        Some((_, Some("-h" | "--help"))) => return Ok(Parsed::Print(USAGE.into())),
        Some((_, Some("-V" | "--version"))) => {
            let v = format!("bko-mondo {}\n", env!("CARGO_PKG_VERSION"));
            return Ok(Parsed::Print(v));
        }
        Some((_, Some("--license"))) => return Ok(Parsed::Print(LICENSE.into())),
        Some((a, _)) => return Err(format!("unknown command {}", text(a))),
        None => return Err("say unpack or check".into()),
    };
    let (mut media, mut target) = (Vec::new(), None);
    let (mut dry_run, mut json) = (false, false);
    while let Some(a) = args.next() {
        let mut dir = |name: &str| match args.next() {
            Some(d) if !d.is_empty() => Ok(PathBuf::from(d)),
            _ => Err(format!("{name} needs a directory")),
        };
        match (a.to_str(), command) {
            (Some("--media"), _) => media.push(dir("--media")?),
            (Some("--target"), Command::Unpack) => {
                if target.replace(dir("--target")?).is_some() {
                    return Err("--target twice".into());
                }
            }
            (Some("--dry-run"), Command::Unpack) => dry_run = true,
            (Some("--json"), _) => json = true,
            (Some("-h" | "--help"), _) => return Ok(Parsed::Print(USAGE.into())),
            _ => return Err(format!("unknown argument {}", text(a))),
        }
    }
    if media.is_empty() {
        return Err("no --media".into());
    }
    Ok(Parsed::Run(Args {
        command,
        media,
        target: target.unwrap_or_else(|| target::DEFAULT.into()),
        dry_run,
        json,
    }))
}

/// Nothing was started: why, on stderr, and as a document where one is
/// expected.
fn refused(json: bool, exit: u8, why: &Refusal) -> u8 {
    eprintln!("bko-mondo: {}", render::plain(&why.text));
    if json {
        print(&render::error(exit, why).pretty());
    }
    exit
}

/// The report is the last thing a run gives: that it couldn't be printed is
/// said where it still can be.
fn print(text: &str) {
    let mut out = io::stdout().lock();
    if let Err(e) = writeln!(out, "{}", text.trim_end()).and_then(|()| out.flush()) {
        eprintln!("bko-mondo: the report can't be printed: {e}");
    }
}

fn run(a: &Args) -> Result<u8, Refusal> {
    let tools = Tools::find(&TOOL_DIRS.map(Path::new));
    let media = Media::open(&a.media, &tools)?;
    let total = media.total();
    let (command, target, outcome) = match a.command {
        Command::Check => {
            let report = check::run(&media, &tools, &mut Progress::new("check", total));
            ("check", None, (report, None))
        }
        Command::Unpack => {
            let mut target = Target::open(&a.target, &a.media)?;
            let outcome = if a.dry_run {
                let mut report = Report::default();
                check::known(&media, &mut report);
                (report, None)
            } else {
                let mut progress = Progress::new("unpack", total);
                let o = unpack::run(&media, &tools, &mut target, &mut progress);
                (o.report, o.stopped)
            };
            ("unpack", Some(target.path), outcome)
        }
    };
    let (report, stopped) = outcome;
    let exit = if stopped.is_some() {
        EXIT_FAILED
    } else {
        report.exit()
    };
    if let Some(why) = &stopped {
        eprintln!("bko-mondo: stopped: {}", render::plain(&why.0));
    }
    let shown = Run {
        command,
        dry_run: a.dry_run && a.command == Command::Unpack,
        media: &media,
        target: target.as_deref(),
        report: &report,
        stopped: stopped.as_ref().map(|s| s.0.as_str()),
        exit,
    };
    if a.json {
        print(&render::json(&shown).pretty());
    } else {
        let mut text = Vec::new();
        // A Vec takes everything.
        let _ = render::text(&shown, &mut text);
        print(&String::from_utf8_lossy(&text));
    }
    Ok(exit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Result<Parsed, String> {
        let args: Vec<OsString> = line.split_whitespace().map(Into::into).collect();
        parse(&args)
    }

    #[test]
    fn a_whole_command_line() {
        let got = args("unpack --media /a --json --media /b --dry-run").unwrap();
        let want = Args {
            command: Command::Unpack,
            media: vec!["/a".into(), "/b".into()],
            target: "/mnt/bko-target".into(),
            dry_run: true,
            json: true,
        };
        assert_eq!(got, Parsed::Run(want));
    }

    #[test]
    fn what_is_not_understood_is_refused_not_passed_over() {
        for bad in [
            "",
            "restore",
            "unpack",
            "unpack --media",
            "unpack --media /a --force",
            "unpack --media /a --target /b --target /c",
            "unpack --media /a stray",
            "check --media /a --target /b",
            "check --media /a --dry-run",
        ] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn holts_no_commit_means_a_dry_run() {
        let on = |v: &str| no_commit(Some(OsStr::new(v)));
        assert_eq!(
            [on("1"), on("yes"), on("0"), on("")],
            [true, true, false, false]
        );
        assert!(!no_commit(None));
    }

    #[test]
    fn the_license_is_the_gpls() {
        assert!(LICENSE.contains("GNU GENERAL PUBLIC LICENSE"));
    }
}
