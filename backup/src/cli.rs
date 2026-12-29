//! The command line (docs/design/bko-backup.md, "CLI").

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
    let first = args
        .first()
        .ok_or("say setup, run, status, stick, check, prune, verify-release or install")?;
    let rest = &args[1..];
    match first.as_str() {
        "-h" | "--help" => {
            no_more(rest, first)?;
            Ok(Command::Help)
        }
        "-V" | "--version" => {
            let mut f = Flags::new(rest, &[], &["--json"], first)?;
            let json = f.json()?;
            f.done()?;
            Ok(Command::Version { json })
        }
        "setup" => {
            let mut f = Flags::new(rest, &["--answers"], &["--new-id"], first)?;
            let answers = f.value("--answers");
            let new_id = f.switch("--new-id");
            f.done()?;
            Ok(Command::Setup { answers, new_id })
        }
        "run" => {
            let mut f = Flags::new(rest, &[], &["--dry-run", "--json", "--no-stick"], first)?;
            let json = f.json()?;
            let dry_run = f.switch("--dry-run");
            let no_stick = f.switch("--no-stick");
            f.done()?;
            Ok(Command::Run {
                dry_run,
                json,
                no_stick,
            })
        }
        "status" => {
            let mut f = Flags::new(rest, &[], &["--json"], first)?;
            let json = f.json()?;
            f.done()?;
            Ok(Command::Status { json })
        }
        "stick" if rest.first().is_some_and(|a| a == "repair") => {
            let mut f = Flags::new(&rest[1..], &["--stick"], &[], "stick repair")?;
            let stick = f.value("--stick");
            f.done()?;
            Ok(Command::StickRepair { stick })
        }
        "stick" => {
            let mut f = Flags::new(rest, &["--stick", "--allow-fixed-disk"], &[], first)?;
            let stick = f.value("--stick");
            let allow_fixed_disk = f.value("--allow-fixed-disk");
            f.done()?;
            if let Some(d) = &allow_fixed_disk {
                if !d.starts_with("/dev/") || d.len() == "/dev/".len() {
                    return Err(format!("--allow-fixed-disk {d}: a disk's /dev path"));
                }
            }
            Ok(Command::Stick {
                stick,
                allow_fixed_disk,
            })
        }
        "check" => {
            let mut f = Flags::new(rest, &[], &["--full", "--repair"], first)?;
            let full = f.switch("--full");
            let repair = f.switch("--repair");
            f.done()?;
            Ok(Command::Check { full, repair })
        }
        "prune" => {
            let mut f = Flags::new(rest, &[], &["--dry-run"], first)?;
            let dry_run = f.switch("--dry-run");
            f.done()?;
            Ok(Command::Prune { dry_run })
        }
        "verify-release" => {
            let (options, mut files): (Vec<String>, Vec<String>) =
                rest.iter().cloned().partition(|a| a.starts_with('-'));
            let mut f = Flags::new(&options, &[], &["--older", "--list"], first)?;
            let older = f.switch("--older");
            let list = f.switch("--list");
            f.done()?;
            if files.is_empty() {
                return Err(format!("{first}: name the release's list, latest.json"));
            }
            let manifest = files.remove(0);
            Ok(Command::VerifyRelease {
                manifest,
                files,
                older,
                list,
            })
        }
        "install" => {
            let mut f = Flags::new(rest, &[], &["--switch"], first)?;
            let switch = f.switch("--switch");
            f.done().map(|()| Command::Install { switch })
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

fn no_more(rest: &[String], cmd: &str) -> Result<(), String> {
    match rest.first() {
        None => Ok(()),
        Some(a) => Err(format!("{cmd}: unexpected argument {a:?}")),
    }
}

/// A command's flags: each given once at most, values non-empty, nothing
/// else on the line.
struct Flags<'a> {
    cmd: &'a str,
    /// Each flag given and its value (a switch's: the flag as given).
    given: Vec<(&'a str, &'a str)>,
}

impl<'a> Flags<'a> {
    fn new(
        args: &'a [String],
        with_value: &[&str],
        switches: &[&str],
        cmd: &'a str,
    ) -> Result<Self, String> {
        let mut given: Vec<(&'a str, &'a str)> = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let a = a.as_str();
            // --json=N: the schema asked for (`api::check_schema`).
            let name = if switches.contains(&"--json") && api::is_json_flag(a) {
                "--json"
            } else {
                a
            };
            let value = if with_value.contains(&name) {
                match it.next() {
                    Some(v) if !v.is_empty() && !v.starts_with('-') => v.as_str(),
                    _ => return Err(format!("{cmd}: {name} needs a value")),
                }
            } else if switches.contains(&name) {
                a
            } else {
                return Err(format!("{cmd}: unknown argument {a:?}"));
            };
            if given.iter().any(|(n, _)| *n == name) {
                return Err(format!("{cmd}: {name} given twice"));
            }
            given.push((name, value));
        }
        Ok(Flags { cmd, given })
    }

    fn take(&mut self, name: &str) -> Option<&'a str> {
        let i = self.given.iter().position(|(n, _)| *n == name)?;
        Some(self.given.remove(i).1)
    }

    fn switch(&mut self, name: &str) -> bool {
        self.take(name).is_some()
    }

    fn value(&mut self, name: &str) -> Option<String> {
        self.take(name).map(str::to_string)
    }

    /// `--json` or `--json=N`, N a schema this bko-backup writes.
    fn json(&mut self) -> Result<bool, String> {
        match self.take("--json") {
            None => Ok(false),
            Some(flag) => {
                api::check_schema(flag)?;
                Ok(true)
            }
        }
    }

    /// Every flag was taken: a flag a command accepts but doesn't read
    /// would be a bug here, not the caller's.
    fn done(self) -> Result<(), String> {
        match self.given.first() {
            None => Ok(()),
            Some((n, _)) => Err(format!("{}: {n} is not read (a bug)", self.cmd)),
        }
    }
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
