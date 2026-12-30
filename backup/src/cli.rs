//! The command line (docs/design/bko-backup.md, "CLI").

use std::{iter, mem};

use crate::api;

pub const USAGE: &str = "\
usage:
  bko-backup setup [--answers FILE] [--new-id]   interactive, once (again to change it)
  bko-backup run [--dry-run] [--json] [--no-stick]
  bko-backup status [--json]
  bko-backup stick [--stick ID] [--allow-fixed-disk /dev/X]
  bko-backup stick repair [--stick ID]
  bko-backup check [--full] [--repair]
  bko-backup prune [--dry-run]   drop old backups now, free their room
  bko-backup verify-release [--older] [--list] MANIFEST [FILE...]   check a release's signature and files
  bko-backup install [--switch]   put this bundle in its place, or over an older one;
                                  asks nothing, sets up nothing (--switch: for backotter-get,
                                  which removes the package next)
  bko-backup --version [--json]
  bko-backup --help

Exit status: 0 checked; 1 failed; 2 bad arguments or config; 3 refused;
4 deferred; 5 checked but partial; 6 repository damaged.
";

/// One command line, parsed.  `json` is whether `--json` (or `--json=1`)
/// was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version {
        json: bool,
    },
    Setup {
        answers: Option<String>,
        new_id: bool,
    },
    Run {
        dry_run: bool,
        json: bool,
        no_stick: bool,
    },
    Status {
        json: bool,
    },
    Stick {
        stick: Option<String>,
        allow_fixed_disk: Option<String>,
    },
    StickRepair {
        stick: Option<String>,
    },
    Check {
        full: bool,
        repair: bool,
    },
    Prune {
        dry_run: bool,
    },
    VerifyRelease {
        manifest: String,
        files: Vec<String>,
        older: bool,
        list: bool,
    },
    Install {
        switch: bool,
    },
}

/// Parses ARGS (without the program's name).
///
/// # Errors
///
/// What is wrong with them: exit status 2.
pub fn parse(args: &[String]) -> Result<Command, String> {
    // autorewritten
    let (cmd, rest) = args
        .split_first()
        .ok_or("say setup, run, status, stick, check, prune, verify-release or install")?;
    match cmd.as_str() {
        "-h" | "--help" => match rest.first() {
            None => Ok(Command::Help),
            Some(a) => Err(format!("{cmd}: unexpected argument {a:?}")),
        },
        "-V" | "--version" => {
            let ([], [json]) = read_flags(cmd, rest, [], ["--json"])?;
            Ok(Command::Version { json })
        }
        "setup" => {
            let ([answers], [new_id]) = read_flags(cmd, rest, ["--answers"], ["--new-id"])?;
            Ok(Command::Setup { answers, new_id })
        }
        "run" => {
            let ([], [dry_run, json, no_stick]) =
                read_flags(cmd, rest, [], ["--dry-run", "--json", "--no-stick"])?;
            Ok(Command::Run {
                dry_run,
                json,
                no_stick,
            })
        }
        "status" => {
            let ([], [json]) = read_flags(cmd, rest, [], ["--json"])?;
            Ok(Command::Status { json })
        }
        "stick" => match rest {
            [word, after @ ..] if word == "repair" => {
                let ([stick], []) = read_flags("stick repair", after, ["--stick"], [])?;
                Ok(Command::StickRepair { stick })
            }
            _ => {
                let ([stick, allow_fixed_disk], []) =
                    read_flags(cmd, rest, ["--stick", "--allow-fixed-disk"], [])?;
                if let Some(d) = &allow_fixed_disk {
                    if !d.starts_with("/dev/") || d == "/dev/" {
                        return Err(format!("--allow-fixed-disk {d}: a disk's /dev path"));
                    }
                }
                Ok(Command::Stick {
                    stick,
                    allow_fixed_disk,
                })
            }
        },
        "check" => {
            let ([], [full, repair]) = read_flags(cmd, rest, [], ["--full", "--repair"])?;
            Ok(Command::Check { full, repair })
        }
        "prune" => {
            let ([], [dry_run]) = read_flags(cmd, rest, [], ["--dry-run"])?;
            Ok(Command::Prune { dry_run })
        }
        "verify-release" => {
            // The options may stand anywhere among the files.
            let (options, files): (Vec<_>, Vec<_>) =
                rest.iter().cloned().partition(|a| a.starts_with('-'));
            let ([], [older, list]) = read_flags(cmd, &options, [], ["--older", "--list"])?;
            let mut files = files.into_iter();
            let manifest = files
                .next()
                .ok_or_else(|| format!("{cmd}: name the release's list, latest.json"))?;
            Ok(Command::VerifyRelease {
                manifest,
                files: files.collect(),
                older,
                list,
            })
        }
        "install" => {
            let ([], [switch]) = read_flags(cmd, rest, [], ["--switch"])?;
            Ok(Command::Install { switch })
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

/// Reads ARGS, which may hold only flags of CMD: those that take a value,
/// and switches.  Each may be given once, a value is never empty nor starts
/// with `-`, and `--json` may be `--json=N`, N a schema this bko-backup
/// writes.
///
/// Returns each flag's value, then whether each switch was given, in the
/// order they are named in the call.
fn read_flags<const V: usize, const S: usize>(
    cmd: &str,
    args: &[String],
    with_value: [&str; V],
    switches: [&str; S],
) -> Result<([Option<String>; V], [bool; S]), String> {
    // autorewritten
    let mut values = [const { None }; V];
    let mut given = [false; S];
    let mut json_as_given = None;
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let name = if api::is_json_flag(arg) {
            json_as_given = Some(arg);
            "--json"
        } else {
            arg
        };
        let value_slot = iter::zip(with_value, &mut values).find(|(flag, _)| *flag == name);
        let switch_slot = iter::zip(switches, &mut given).find(|(flag, _)| *flag == name);
        let twice = if let Some((_, slot)) = value_slot {
            let value = rest
                .next()
                .filter(|v| !v.is_empty() && !v.starts_with('-'))
                .ok_or_else(|| format!("{cmd}: {name} needs a value"))?;
            slot.replace(value.clone()).is_some()
        } else if let Some((_, slot)) = switch_slot {
            mem::replace(slot, true)
        } else {
            return Err(format!("{cmd}: unknown argument {arg:?}"));
        };
        if twice {
            return Err(format!("{cmd}: {name} given twice"));
        }
    }
    // Last: any other mistake on the line is told before a wrong schema.
    if let Some(flag) = json_as_given {
        api::check_schema(flag)?;
    }
    Ok((values, given))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &str) -> Result<Command, String> {
        let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        parse(&args)
    }

    #[test]
    fn every_command() {
        assert_eq!(p("--help"), Ok(Command::Help));
        assert_eq!(p("-V"), Ok(Command::Version { json: false }));
        assert_eq!(p("--version --json"), Ok(Command::Version { json: true }));
        assert_eq!(p("--version --json=1"), Ok(Command::Version { json: true }));
        assert_eq!(
            p("setup --new-id --answers /root/a.json"),
            Ok(Command::Setup {
                answers: Some("/root/a.json".into()),
                new_id: true
            })
        );
        assert_eq!(
            p("setup"),
            Ok(Command::Setup {
                answers: None,
                new_id: false
            })
        );
        assert_eq!(
            p("run --json --no-stick --dry-run"),
            Ok(Command::Run {
                dry_run: true,
                json: true,
                no_stick: true
            })
        );
        assert_eq!(p("status"), Ok(Command::Status { json: false }));
        assert_eq!(
            p("stick --stick 1234 --allow-fixed-disk /dev/sdb"),
            Ok(Command::Stick {
                stick: Some("1234".into()),
                allow_fixed_disk: Some("/dev/sdb".into())
            })
        );
        assert_eq!(
            p("stick repair --stick ab"),
            Ok(Command::StickRepair {
                stick: Some("ab".into())
            })
        );
        assert_eq!(
            p("check --full --repair"),
            Ok(Command::Check {
                full: true,
                repair: true
            })
        );
        assert_eq!(p("prune"), Ok(Command::Prune { dry_run: false }));
        assert_eq!(p("prune --dry-run"), Ok(Command::Prune { dry_run: true }));
        assert_eq!(
            p("verify-release latest.json"),
            Ok(Command::VerifyRelease {
                manifest: "latest.json".into(),
                files: Vec::new(),
                older: false,
                list: false
            })
        );
        assert_eq!(
            p("verify-release --list l.json a.deb --older b.img"),
            Ok(Command::VerifyRelease {
                manifest: "l.json".into(),
                files: vec!["a.deb".into(), "b.img".into()],
                older: true,
                list: true
            })
        );
        for (line, switch) in [("install", false), ("install --switch", true)] {
            assert_eq!(p(line), Ok(Command::Install { switch }));
        }
    }

    #[test]
    fn refusals() {
        for (line, why) in [
            ("", "say setup"),
            ("backup", "unknown command"),
            ("run --dry-run --dry-run", "given twice"),
            ("run --json --json=1", "given twice"),
            ("run -x", "unknown argument"),
            ("run --stick a", "unknown argument"),
            ("status --json=2", "schema 1"),
            ("--version --json=x", "schema 1"),
            ("--version extra", "unknown argument"),
            ("--help me", "unexpected argument"),
            ("setup --answers", "needs a value"),
            ("setup --answers --new-id", "needs a value"),
            ("stick --allow-fixed-disk sdb", "/dev path"),
            ("stick --allow-fixed-disk /dev/", "/dev path"),
            (
                "stick repair --allow-fixed-disk /dev/sdb",
                "unknown argument",
            ),
            ("check --json", "unknown argument"),
            ("prune --full", "unknown argument"),
            ("prune latest", "unknown argument"),
            ("setup --json", "unknown argument"),
            ("", "or install"),
            ("install /usr/local", "unknown argument"),
            ("install --switch --switch", "given twice"),
            ("verify-release", "name the release's list"),
            ("verify-release --older", "name the release's list"),
            ("verify-release l.json --json", "unknown argument"),
            ("verify-release l.json --key x", "unknown argument"),
            ("verify-release --list l.json --list", "given twice"),
        ] {
            let e = p(line).expect_err(line);
            assert!(e.contains(why), "{line}: {e}");
        }
    }

    #[test]
    fn usage_lists_every_command() {
        for c in [
            "setup",
            "run",
            "status",
            "stick [",
            "stick repair",
            "check",
            "prune",
            "verify-release",
            "install",
            "--version",
        ] {
            assert!(USAGE.contains(&format!("bko-backup {c}")), "{c}");
        }
    }
}
