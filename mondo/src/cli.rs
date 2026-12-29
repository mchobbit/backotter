//! The command line.

use crate::check;
use crate::codec::{TOOL_DIRS, Tools};
use crate::json::Obj;
use crate::layout::room::Fill;
use crate::layout::run::{self as layout, Action, With};
use crate::layout::{Answers, Stop, make, system};
use crate::media::Media;
use crate::progress::Progress;
use crate::render::{self, Run};
use crate::report::{
    Code, EXIT_BAD_ARGS, EXIT_FAILED, EXIT_NO_ROOM, EXIT_OK, Item, Refusal, Report,
};
use crate::room::{self, Fits, Room};
use crate::target::{self, Target};
use crate::unpack;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
Usage: bko-mondo unpack --media DIR [--media DIR]... [--target DIR] [--layout FILE] [--dry-run] [--json]
       bko-mondo check --media DIR [--media DIR]... [--layout FILE] [--json]
       bko-mondo layout --media DIR [--media DIR]... [--set NAME=VALUE]... [--output FILE] [--json]
       bko-mondo layout --check FILE --media DIR [--media DIR]... [--json]
       bko-mondo layout --accept FILE --media DIR [--media DIR]... [--hash HEX] [--json]
       bko-mondo systems [--json]

unpack restores the files of a Mondo Rescue backup into a mounted, empty tree
(--target, by default /mnt/bko-target), between `bko-holt load --through mount`
and `bko-holt load --only boot`.  check reads the whole backup and writes
nothing.  layout works out how the disks were divided, for `bko-holt load`, and
says what in it is a guess.  systems lists the systems that layout takes, each
with what --set os= wants for it; it needs no backup.

  --media DIR   a medium of the backup, mounted or copied; all of them are
                needed, in any order
  --target DIR  the tree to restore into
  --layout FILE unpack: only with a layout that is of this backup, is accepted,
                and has its file systems mounted in the target.  check: say too
                whether the files fit on the file systems of this layout, which
                needn't be accepted yet
  --dry-run     make every check that comes before writing, then stop
  --output FILE write the layout to a new file; without it, only show it
  --set NAME=VALUE
                a value that the backup lacks, or another one than it has:
                vda.table, vda.id, vda.sectors, vda.sector-size, vda2.start,
                vda2.sectors, vda2.type, vda2.uuid, vda2.fs-uuid, vdb.use,
                VG/LV.extents, VG/LV.fs-uuid, boot.entry, boot.generator,
                boot.disk; or which system it is, where no os-release says it:
                os=ID:VERSION
  --check FILE  look at a layout made before, perhaps edited since
  --accept FILE the same, then ask, and mark it as accepted: bko-holt loads no
                layout with a guess in it before that, and only says that it
                is \"not a bko-holt dump\"
  --hash HEX    for a program that has shown the points itself: accept without
                asking what has this token (--json).  Not with a terminal on
                stdin
  --json        one JSON document on stdout instead of text
  -h, --help    this text
  -V, --version
  --license

Exit status: 0 everything restored (check: no damage found, and with --layout
the files fit; layout: nothing in it waits for a yes), 1 stopped after writing
began, 2 bad arguments, 3 refused before anything was written, 4 finished, but
not everything is as in the backup: the report lists each path (layout: points
are open, see --accept), 7 (check --layout) the files don't fit, or may not.
";

/// In the binary, so whatever ships it ships its license too.
const LICENSE: &str = include_str!("../../LICENSE");

/// bko-holt's: who sets it wants nothing written by anything.
const NO_COMMIT_VAR: &str = "BKO_HOLT_NO_COMMIT";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Unpack {
        target: PathBuf,
        layout: Option<PathBuf>,
    },
    Check {
        /// Whose file systems the files are to fit on.
        layout: Option<PathBuf>,
    },
    Layout(Action),
    /// What `layout` takes.
    Systems,
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    command: Command,
    media: Vec<PathBuf>,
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
            let tools = Tools::find(&TOOL_DIRS.map(Path::new));
            let done = match &a.command {
                Command::Layout(action) => with_layout(action, &a, &tools),
                Command::Systems => Ok(systems(a.json)),
                _ => run(&a, &tools).map_err(Into::into),
            };
            done.unwrap_or_else(|f| refused(a.json, f.exit, &f.stop))
        }
        Err(text) => {
            let json = args.iter().any(|a| a == "--json");
            if !json {
                eprintln!("{USAGE}");
            }
            refused(json, EXIT_BAD_ARGS, &Refusal::new(make::USAGE, text).into())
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
        Some((_, Some(c @ ("unpack" | "check" | "layout" | "systems")))) => c,
        Some((_, Some("-h" | "--help"))) => return Ok(Parsed::Print(USAGE.into())),
        Some((_, Some("-V" | "--version"))) => {
            let v = format!("bko-mondo {}\n", env!("CARGO_PKG_VERSION"));
            return Ok(Parsed::Print(v));
        }
        Some((_, Some("--license"))) => return Ok(Parsed::Print(LICENSE.into())),
        Some((a, _)) => return Err(format!("unknown command {}", text(a))),
        None => return Err("say unpack, check, layout or systems".into()),
    };
    let (mut media, mut set) = (Vec::new(), Vec::new());
    // The options that are given once, with their values.
    let mut once: BTreeMap<&str, OsString> = BTreeMap::new();
    let (mut dry_run, mut json) = (false, false);
    while let Some(a) = args.next() {
        let Some(name) = a.to_str() else {
            return Err(format!("unknown argument {}", text(a)));
        };
        let mut value = |what: &str| match args.next() {
            Some(d) if !d.is_empty() => Ok(d.clone()),
            _ => Err(format!("{name} needs {what}")),
        };
        match (name, command) {
            ("--media", "unpack" | "check" | "layout") => media.push(value("a directory")?.into()),
            ("--dry-run", "unpack") => dry_run = true,
            ("--json", _) => json = true,
            ("-h" | "--help", _) => return Ok(Parsed::Print(USAGE.into())),
            ("--set", "layout") => {
                let v = value("NAME=VALUE")?;
                set.push(v.into_string().map_err(|v| format!("--set {}", text(&v)))?);
            }
            ("--target", "unpack")
            | ("--layout", "unpack" | "check")
            | ("--output" | "--check" | "--accept" | "--hash", "layout") => {
                let what = match name {
                    "--target" => "a directory",
                    "--hash" => "a token",
                    _ => "a file",
                };
                if once.insert(name, value(what)?).is_some() {
                    return Err(format!("{name} twice"));
                }
            }
            _ => return Err(format!("unknown argument {}", text(a))),
        }
    }
    if media.is_empty() && command != "systems" {
        return Err("no --media".into());
    }
    let command = match command {
        "unpack" => Command::Unpack {
            target: once
                .remove("--target")
                .map_or_else(|| target::DEFAULT.into(), Into::into),
            layout: once.remove("--layout").map(Into::into),
        },
        "check" => Command::Check {
            layout: once.remove("--layout").map(Into::into),
        },
        "systems" => Command::Systems,
        _ => Command::Layout(action(&set, once)?),
    };
    Ok(Parsed::Run(Args {
        command,
        media,
        dry_run,
        json,
    }))
}

/// Which of the three forms, from the options of `layout`.
fn action(set: &[String], mut once: BTreeMap<&str, OsString>) -> Result<Action, String> {
    let mut take = |name: &str| once.remove(name);
    let (output, check) = (take("--output"), take("--check"));
    let (accept, hash) = (take("--accept"), take("--hash"));
    let hash = hash.map(token).transpose()?;
    match (check, accept) {
        (Some(_), Some(_)) => return Err("--check and --accept don't go together".into()),
        (None, None) => {}
        // A layout has its answers in it, and stays where it is.
        _ if !set.is_empty() => return Err("--set is only for a new layout".into()),
        _ if output.is_some() => return Err("--output is only for a new layout".into()),
        (None, Some(file)) => {
            let file = file.into();
            return Ok(Action::Accept { file, hash });
        }
        (Some(file), None) if hash.is_none() => return Ok(Action::Check(file.into())),
        (Some(_), None) => {}
    }
    if hash.is_some() {
        return Err("--hash goes with --accept".into());
    }
    Ok(Action::Make {
        answers: Answers::parse(set)?,
        output: output.map(Into::into),
    })
}

/// A SHA-256 in hex, in the case it is compared in.
fn token(hash: OsString) -> Result<String, String> {
    let hex = |h: &String| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit());
    let hash = hash.into_string().ok().filter(hex);
    let hash = hash.ok_or("--hash needs the token's 64 hex digits")?;
    Ok(hash.to_ascii_lowercase())
}

/// Nothing was started: why, on stderr, and as a document where one is
/// expected.
fn refused(json: bool, exit: u8, stop: &Stop) -> u8 {
    // One that lists all that is missing has a line for each.
    for (i, line) in stop.why.text.lines().enumerate() {
        let start = if i == 0 { "bko-mondo: " } else { "  " };
        eprintln!("{start}{}", render::plain(line.trim_start()));
    }
    for f in &stop.faults {
        eprintln!("  {}: {}", render::plain(&f.path), render::plain(&f.text));
    }
    if json {
        print(&render::error(exit, stop).pretty());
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

fn with_layout(action: &Action, a: &Args, tools: &Tools) -> Result<u8, layout::Failed> {
    let with = With {
        media: &a.media,
        tools,
        no_commit: a.dry_run,
        json: a.json,
    };
    let done = layout::run(action, with)?;
    print(&done.out);
    Ok(done.exit)
}

/// Every system that `layout` takes, from its own table.
fn systems(json: bool) -> u8 {
    if json {
        let one = |(name, os): (&str, String)| Obj::new().set("name", name).set("os", os);
        let all: Vec<Obj> = system::all().map(one).collect();
        let doc = render::head("bko-mondo-systems", EXIT_OK).set("systems", all);
        print(&doc.build().pretty());
    } else {
        let line = |(name, os)| format!("{name:<18}  os={os}\n");
        print(&system::all().map(line).collect::<String>());
    }
    EXIT_OK
}

fn run(a: &Args, tools: &Tools) -> Result<u8, Stop> {
    let media = Media::open(&a.media, tools)?;
    let total = media.total();
    let mut look_at = None;
    let mut fills: Option<Vec<Fill>> = None;
    let (command, target, outcome) = match &a.command {
        Command::Unpack { target, layout } => {
            let layout = layout
                .as_ref()
                .map(|f| layout::usable(f, &a.media, &media, tools))
                .transpose()?;
            let mut target = Target::open(target, &a.media)?;
            if let Some(l) = &layout {
                unpack::is_mounted(&l.layout, &target.mounts)?;
            }
            let places = layout.as_ref().map_or(&[][..], |l| &l.places);
            let close = room::enough(&media, tools, &target, places)?;
            look_at = layout.map(|l| l.look_at);
            let outcome = if a.dry_run {
                let mut report = Report::default();
                check::known(&media, &mut report);
                for text in close {
                    report.note(Item::general(Code::LittleRoom, text));
                }
                (report, None)
            } else {
                for text in close {
                    eprintln!("bko-mondo unpack: {}.  Trying it", render::plain(&text));
                }
                let mut progress = Progress::new("unpack", total);
                let o = unpack::run(&media, tools, &mut target, &mut progress);
                (o.report, o.stopped)
            };
            ("unpack", Some(target.path), outcome)
        }
        // These have ways of their own.
        Command::Layout(_) | Command::Systems => {
            return Err(Refusal::new(make::USAGE, "not here").into());
        }
        Command::Check { layout } => {
            let places = layout.as_ref().map(|f| layout::places(f, &media, tools));
            let places = places.transpose()?;
            let volumes = places.iter().flatten().map(|p| p.volume.clone());
            let mut room = places.is_some().then(|| Room::new(volumes.collect()));
            let mut progress = Progress::new("check", total);
            let report = check::run(&media, tools, &mut progress, room.as_mut());
            fills = places.zip(room).map(|(places, room)| {
                let all = places.into_iter().zip(room.needs());
                all.map(|(place, need)| Fill { place, need }).collect()
            });
            ("check", None, (report, None))
        }
    };
    let (report, stopped) = outcome;
    let exit = ended(&report, stopped.is_some(), fills.as_deref());
    if let Some(why) = &stopped {
        eprintln!("bko-mondo: stopped: {}", render::plain(&why.0));
    }
    let shown = Run {
        command,
        dry_run: a.dry_run && target.is_some(),
        media: &media,
        target: target.as_deref(),
        report: &report,
        stopped: stopped.as_ref().map(|s| s.0.as_str()),
        exit,
        room: fills.as_deref(),
        look_at: look_at
            .as_deref()
            .filter(|_| !a.dry_run && stopped.is_none()),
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

/// The exit status after REPORT.  Whoever goes by it erases a disk next: so it must be
/// certain that the files fit, as FILLS has them.
fn ended(report: &Report, stopped: bool, fills: Option<&[Fill]>) -> u8 {
    let mut fills = fills.unwrap_or_default().iter();
    if stopped {
        EXIT_FAILED
    } else if fills.any(|f| f.fits() != Fits::Yes) {
        EXIT_NO_ROOM
    } else {
        report.exit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::tests::fill;
    use crate::report::EXIT_INCOMPLETE;

    #[test]
    fn only_a_whole_backup_that_fits_ends_well() {
        let good = Report::default();
        let mut bad = Report::default();
        bad.incomplete(Item::general(Code::SetDamaged, "x"));
        let (yes, unsure, no) = (fill(97), fill(98), fill(101));
        for (report, stopped, fills, want) in [
            (&good, false, None, EXIT_OK),
            (&good, false, Some(vec![]), EXIT_OK),
            (&good, false, Some(vec![yes.clone(), yes.clone()]), EXIT_OK),
            (&good, false, Some(vec![yes.clone(), unsure]), EXIT_NO_ROOM),
            (
                &good,
                false,
                Some(vec![no.clone(), yes.clone()]),
                EXIT_NO_ROOM,
            ),
            // Nearly every backup lacks something: that the files don't fit is told apart.
            (&bad, false, Some(vec![yes]), EXIT_INCOMPLETE),
            (&bad, false, Some(vec![no.clone()]), EXIT_NO_ROOM),
            (&good, true, None, EXIT_FAILED),
            (&good, true, Some(vec![no]), EXIT_FAILED),
        ] {
            let got = ended(report, stopped, fills.as_deref());
            assert_eq!(got, want, "{fills:?}");
        }
    }

    fn args(line: &str) -> Result<Parsed, String> {
        let args: Vec<OsString> = line.split_whitespace().map(Into::into).collect();
        parse(&args)
    }

    #[test]
    fn a_whole_command_line() {
        let got = args("unpack --media /a --json --media /b --dry-run").unwrap();
        let want = Args {
            command: Command::Unpack {
                target: "/mnt/bko-target".into(),
                layout: None,
            },
            media: vec!["/a".into(), "/b".into()],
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
            "check --media /a --layout /b --layout /b",
            "layout --media /a --layout /b",
            "unpack --media /a --layout",
            "unpack --media /a --set vda.table=gpt",
            "layout",
            "layout --media /a --target /b",
            "layout --media /a --dry-run",
            "layout --media /a --output",
            "layout --media /a --output /b --output /c",
            "layout --media /a --set",
            "layout --media /a --set vda.table",
            "layout --media /a --set vda.table=gpt --set vda.table=gpt",
            "layout --media /a --check /b --accept /b",
            "layout --media /a --check /b --set vda.table=gpt",
            "layout --media /a --accept /b --output /c",
            "layout --media /a --check /b --hash TOKEN",
            "layout --media /a --hash TOKEN",
            "layout --media /a --accept /b --hash 12",
            "systems --media /a",
            "systems --set os=debian:12",
            "systems stray",
        ] {
            let bad = &bad.replace("TOKEN", &"0".repeat(64));
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_list_of_systems_needs_no_backup() {
        for (line, json) in [("systems", false), ("systems --json", true)] {
            let want = Args {
                command: Command::Systems,
                media: Vec::new(),
                dry_run: false,
                json,
            };
            assert_eq!(args(line), Ok(Parsed::Run(want)));
        }
    }

    #[test]
    fn the_three_forms_of_layout() {
        let of = |line: &str| match args(line).unwrap() {
            Parsed::Run(Args {
                command: Command::Layout(a),
                ..
            }) => a,
            p => panic!("{p:?}"),
        };
        let got = of("layout --set vda.use=no --media /a --output o --set vdb.table=dos");
        let want = Action::Make {
            answers: Answers::parse(&["vda.use=no", "vdb.table=dos"]).unwrap(),
            output: Some("o".into()),
        };
        assert_eq!(got, want);
        assert_eq!(of("layout --media /a --check f"), Action::Check("f".into()));
        let hash = "AB".repeat(32);
        let got = of(&format!("layout --media /a --accept f --hash {hash}"));
        let want = Action::Accept {
            file: "f".into(),
            hash: Some("ab".repeat(32)),
        };
        assert_eq!(got, want);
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
