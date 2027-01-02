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
  bko-backup stick write [--manifest FILE] [--device /dev/X] IMAGE   erase a USB stick and
                                  write the rescue image to it (asks first)
  bko-backup stick update [--manifest FILE | --sha256 SUM] [--serial SERIAL] [IMAGE]   replace the
                                  rescue system on a stick, and keep its settings and backups
                                  (asks first); without --serial, list the sticks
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
    StickWrite {
        image: String,
        manifest: Option<String>,
        device: Option<String>,
    },
    StickUpdate {
        serial: Option<String>,
        /// There whenever `serial` is.
        image: Option<String>,
        manifest: Option<String>,
        sha256: Option<String>,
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

/// `stick update`'s command line AFTER those words.
fn stick_update(after: &[String]) -> Result<Command, String> {
    const CMD: &str = "stick update";
    const VALUED: [&str; 3] = ["--manifest", "--sha256", "--serial"];
    // The image stands last; not so what belongs to the option before it.
    let (image, options) = match after {
        [.., flag, _] if VALUED.contains(&flag.as_str()) => (None, after),
        [options @ .., last] if !last.starts_with('-') => (Some(last.clone()), options),
        _ => (None, after),
    };
    let ([manifest, sha256, serial], []) = read_flags(CMD, options, VALUED, [])?;
    if manifest.is_some() && sha256.is_some() {
        return Err(format!("{CMD}: give --manifest or --sha256, not both"));
    }
    if let Some(sum) = &sha256
        && (sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(format!("--sha256 {sum}: a sum has 64 hexadecimal digits"));
    }
    if serial.is_some() && image.is_none() {
        return Err(format!("{CMD}: name the image last"));
    }
    Ok(Command::StickUpdate {
        serial,
        image,
        manifest,
        sha256,
    })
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
            [word, after @ ..] if word == "write" => {
                let Some((image, options)) =
                    after.split_last().filter(|(i, _)| !i.starts_with('-'))
                else {
                    return Err("stick write: name the image last".into());
                };
                let ([manifest, device], []) =
                    read_flags("stick write", options, ["--manifest", "--device"], [])?;
                if let Some(d) = device.as_deref().filter(|d| !below_dev(d)) {
                    return Err(format!("--device {d}: a disk's /dev path"));
                }
                Ok(Command::StickWrite {
                    image: image.clone(),
                    manifest,
                    device,
                })
            }
            [word, after @ ..] if word == "update" => stick_update(after),
            _ => {
                let ([stick, allow_fixed_disk], []) =
                    read_flags(cmd, rest, ["--stick", "--allow-fixed-disk"], [])?;
                if let Some(d) = allow_fixed_disk.as_deref().filter(|d| !below_dev(d)) {
                    return Err(format!("--allow-fixed-disk {d}: a disk's /dev path"));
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

/// Whether D can be a disk's path.
fn below_dev(d: &str) -> bool {
    d.strip_prefix("/dev/").is_some_and(|name| !name.is_empty())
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

    /// Parses LINE, its arguments parted by white space.
    fn p(line: &str) -> Result<Command, String> {
        parse_args(&line.split_whitespace().collect::<Vec<_>>())
    }

    /// Parses ARGS as they are: empty ones, ones with spaces.
    fn parse_args(args: &[&str]) -> Result<Command, String> {
        parse(&args.iter().map(ToString::to_string).collect::<Vec<_>>())
    }

    /// The commands but `stick` and `verify-release`, each bare, with each
    /// flag alone and with all, in another order than the usage's.
    #[test]
    fn every_command() {
        // autorewritten
        for line in ["--help", "-h"] {
            assert_eq!(p(line), Ok(Command::Help), "{line}");
        }
        for (line, json) in [
            ("--version", false),
            ("-V", false),
            ("--version --json", true),
            ("-V --json", true),
        ] {
            assert_eq!(p(line), Ok(Command::Version { json }), "{line}");
        }
        for (line, answers, new_id) in [
            ("setup", None, false),
            ("setup --answers /root/a.json", Some("/root/a.json"), false),
            ("setup --new-id", None, true),
            ("setup --new-id --answers a-b", Some("a-b"), true),
        ] {
            let answers = answers.map(str::to_string);
            assert_eq!(p(line), Ok(Command::Setup { answers, new_id }), "{line}");
        }
        for (line, dry_run, json, no_stick) in [
            ("run", false, false, false),
            ("run --dry-run", true, false, false),
            ("run --json", false, true, false),
            ("run --no-stick", false, false, true),
            ("run --json --no-stick --dry-run", true, true, true),
        ] {
            let run = Command::Run {
                dry_run,
                json,
                no_stick,
            };
            assert_eq!(p(line), Ok(run), "{line}");
        }
        for (line, json) in [("status", false), ("status --json", true)] {
            assert_eq!(p(line), Ok(Command::Status { json }), "{line}");
        }
        for (line, full, repair) in [
            ("check", false, false),
            ("check --full", true, false),
            ("check --repair", false, true),
            ("check --repair --full", true, true),
        ] {
            assert_eq!(p(line), Ok(Command::Check { full, repair }), "{line}");
        }
        for (line, dry_run) in [("prune", false), ("prune --dry-run", true)] {
            assert_eq!(p(line), Ok(Command::Prune { dry_run }), "{line}");
        }
        for (line, switch) in [("install", false), ("install --switch", true)] {
            assert_eq!(p(line), Ok(Command::Install { switch }), "{line}");
        }
    }

    #[test]
    fn stick_write() {
        for (line, manifest, device) in [
            ("stick write a.img", None, None),
            (
                "stick write --device /dev/sdb a.img",
                None,
                Some("/dev/sdb"),
            ),
            (
                "stick write --device /dev/sdb --manifest /m/latest.json a.img",
                Some("/m/latest.json"),
                Some("/dev/sdb"),
            ),
        ] {
            let command = Command::StickWrite {
                image: "a.img".into(),
                manifest: manifest.map(str::to_string),
                device: device.map(str::to_string),
            };
            assert_eq!(p(line), Ok(command), "{line}");
        }
    }

    #[test]
    fn stick_update() {
        let sum = "0A".repeat(32);
        for (line, serial, image, manifest, sha256) in [
            ("stick update".to_string(), None, None, None, None),
            ("stick update a.img".into(), None, Some("a.img"), None, None),
            (
                "stick update --serial 07 a.img".into(),
                Some("07"),
                Some("a.img"),
                None,
                None,
            ),
            (
                "stick update --manifest /m --serial 07 a.img".into(),
                Some("07"),
                Some("a.img"),
                Some("/m"),
                None,
            ),
            (
                format!("stick update --serial 07 --sha256 {sum} a.img"),
                Some("07"),
                Some("a.img"),
                None,
                Some(sum.as_str()),
            ),
        ] {
            let text = |t: Option<&str>| t.map(str::to_string);
            let want = Command::StickUpdate {
                serial: text(serial),
                image: text(image),
                manifest: text(manifest),
                sha256: text(sha256),
            };
            assert_eq!(p(&line), Ok(want), "{line}");
        }
        // Without its image, what stands last is the serial number.
        let last = Err("stick update: name the image last".to_string());
        assert_eq!(p("stick update --serial 07"), last);
        let both = format!("stick update --manifest /m --sha256 {sum} i");
        assert!(p(&both).unwrap_err().contains("not both"));
        for bad in ["0a", &"0g".repeat(32), &"0a".repeat(33)] {
            let e = p(&format!("stick update --sha256 {bad} i")).unwrap_err();
            assert_eq!(
                e,
                format!("--sha256 {bad}: a sum has 64 hexadecimal digits")
            );
        }
    }

    #[test]
    fn stick_and_stick_repair() {
        // autorewritten
        for (line, stick, disk) in [
            ("stick", None, None),
            ("stick --stick 1234", Some("1234"), None),
            ("stick --allow-fixed-disk /dev//", None, Some("/dev//")),
            (
                "stick --allow-fixed-disk /dev/sdb --stick 1234",
                Some("1234"),
                Some("/dev/sdb"),
            ),
            // `repair` is a command's word only right after `stick`.
            ("stick --stick repair", Some("repair"), None),
        ] {
            let command = Command::Stick {
                stick: stick.map(str::to_string),
                allow_fixed_disk: disk.map(str::to_string),
            };
            assert_eq!(p(line), Ok(command), "{line}");
        }
        for (line, stick) in [
            ("stick repair", None),
            ("stick repair --stick ab", Some("ab")),
        ] {
            let stick = stick.map(str::to_string);
            assert_eq!(p(line), Ok(Command::StickRepair { stick }), "{line}");
        }
    }

    /// Its options stand anywhere; the first other argument is the list.
    #[test]
    fn verify_release() {
        // autorewritten
        for (line, manifest, files, older, list) in [
            ("latest.json", "latest.json", &[][..], false, false),
            ("--older l.json", "l.json", &[], true, false),
            ("l.json --list", "l.json", &[], false, true),
            (
                "l.json l.json b a a",
                "l.json",
                &["l.json", "b", "a", "a"],
                false,
                false,
            ),
            (
                "--list l.json a --older b",
                "l.json",
                &["a", "b"],
                true,
                true,
            ),
        ] {
            let command = Command::VerifyRelease {
                manifest: manifest.into(),
                files: files.iter().map(ToString::to_string).collect(),
                older,
                list,
            };
            assert_eq!(p(&format!("verify-release {line}")), Ok(command), "{line}");
        }
    }

    /// `--json=N`, with every command that writes JSON.
    #[test]
    fn json_schemas() {
        // autorewritten
        for cmd in ["--version", "-V", "run", "status"] {
            let plain = p(&format!("{cmd} --json"));
            assert!(plain.is_ok(), "{cmd}: {plain:?}");
            assert_eq!(p(&format!("{cmd} --json=1")), plain, "{cmd}");
            for flag in ["--json=", "--json=0", "--json=2", "--json=-1", "--json=x"] {
                let why =
                    format!("{flag}: this bko-backup writes schema 1 of its JSON documents only");
                assert_eq!(p(&format!("{cmd} {flag}")), Err(why), "{cmd} {flag}");
            }
        }
    }

    #[test]
    fn values_needed() {
        // autorewritten
        for (cmd, flag) in [
            ("setup", "--answers"),
            ("stick", "--stick"),
            ("stick", "--allow-fixed-disk"),
            ("stick repair", "--stick"),
            ("stick write", "--manifest"),
            ("stick write", "--device"),
            ("stick update", "--manifest"),
            ("stick update", "--sha256"),
            ("stick update", "--serial"),
        ] {
            // The image stands last, so after the value.
            let image: &[&str] = if cmd == "stick write" { &["i"] } else { &[] };
            let needed = Err(format!("{cmd}: {flag} needs a value"));
            if image.is_empty() {
                assert_eq!(p(&format!("{cmd} {flag}")), needed, "{cmd} {flag}");
            }
            for value in ["", "-", "--", "-x", "--new-id", flag] {
                let args = cmd.split(' ').chain([flag, value]);
                let args: Vec<&str> = args.chain(image.iter().copied()).collect();
                assert_eq!(parse_args(&args), needed, "{args:?}");
            }
        }
    }

    /// Holds each row of TABLE, `line => error`, against the parser.
    fn refused(table: &str) {
        for row in table.trim().lines() {
            let (line, why) = row.trim().split_once(" => ").unwrap();
            assert_eq!(p(line), Err(why.to_string()), "{line}");
        }
    }

    #[test]
    fn refusals() {
        // autorewritten
        assert_eq!(
            p(""),
            Err("say setup, run, status, stick, check, prune, verify-release or install".into())
        );
        refused(
            r#"
            backup => unknown command "backup"
            Run => unknown command "Run"
            repair => unknown command "repair"
            help => unknown command "help"
            --json => unknown command "--json"
            -v => unknown command "-v"
            "#,
        );
        // Not a flag of this command, or no flag at all.
        refused(
            r#"
            --help me => --help: unexpected argument "me"
            -h --json => -h: unexpected argument "--json"
            --version extra => --version: unknown argument "extra"
            -V -V => -V: unknown argument "-V"
            setup --ANSWERS a => setup: unknown argument "--ANSWERS"
            run -x => run: unknown argument "-x"
            run - => run: unknown argument "-"
            run -- => run: unknown argument "--"
            run --help => run: unknown argument "--help"
            run --dry => run: unknown argument "--dry"
            run --Dry-run => run: unknown argument "--Dry-run"
            run --dry-run=1 => run: unknown argument "--dry-run=1"
            run --jsonx => run: unknown argument "--jsonx"
            status --json 1 => status: unknown argument "1"
            check --json=1 => check: unknown argument "--json=1"
            prune latest => prune: unknown argument "latest"
            stick --sti a => stick: unknown argument "--sti"
            stick --stick=a => stick: unknown argument "--stick=a"
            stick repairs => stick: unknown argument "repairs"
            stick --stick a repair => stick: unknown argument "repair"
            stick repair repair => stick repair: unknown argument "repair"
            stick --stick a write i => stick: unknown argument "write"
            stick write => stick write: name the image last
            stick write i --device => stick write: name the image last
            stick write i --device /dev/sdb => stick write: unknown argument "i"
            stick write i j => stick write: unknown argument "i"
            stick write --yes i => stick write: unknown argument "--yes"
            stick update --yes i => stick update: unknown argument "--yes"
            stick update --device /dev/sdb i => stick update: unknown argument "--device"
            stick update i j => stick update: unknown argument "i"
            stick update i --serial => stick update: unknown argument "i"
            stick write --json i => stick write: unknown argument "--json"
            install /usr/local => install: unknown argument "/usr/local"
            verify-release l.json - => verify-release: unknown argument "-"
            verify-release -- l.json => verify-release: unknown argument "--"
            verify-release l.json --key x => verify-release: unknown argument "--key"
            "#,
        );
        // Twice, with something between, in two forms or with two values.
        refused(
            "
            run --json --no-stick --json=1 => run: --json given twice
            status --json=1 --json => status: --json given twice
            setup --answers a --new-id --answers b => setup: --answers given twice
            verify-release --list l.json --list => verify-release: --list given twice
            ",
        );
        // A disk that isn't a path below /dev; no list.
        refused(
            "
            stick --allow-fixed-disk x/dev/sdb => --allow-fixed-disk x/dev/sdb: a disk's /dev path
            stick --allow-fixed-disk /DEV/sdb => --allow-fixed-disk /DEV/sdb: a disk's /dev path
            stick --allow-fixed-disk /dev => --allow-fixed-disk /dev: a disk's /dev path
            stick --allow-fixed-disk /dev/ => --allow-fixed-disk /dev/: a disk's /dev path
            stick write --device sdb i => --device sdb: a disk's /dev path
            stick write --device /dev/ i => --device /dev/: a disk's /dev path
            verify-release => verify-release: name the release's list, latest.json
            verify-release --older => verify-release: name the release's list, latest.json
            ",
        );
    }

    /// Of several mistakes the first on the line is told; a wrong schema, a
    /// wrong disk and a missing list only when there is no other.
    #[test]
    fn which_mistake_is_told() {
        // autorewritten
        refused(
            r#"
            backup --json=2 => unknown command "backup"
            --help a b => --help: unexpected argument "a"
            run -x --json --json => run: unknown argument "-x"
            run --json --json -x => run: --json given twice
            stick --stick a --stick => stick: --stick needs a value
            stick --stick a --stick b -x => stick: --stick given twice
            run --json=2 -x => run: unknown argument "-x"
            run --json=2 --json=3 => run: --json given twice
            check --json=2 => check: unknown argument "--json=2"
            stick --allow-fixed-disk sdb -x => stick: unknown argument "-x"
            stick --allow-fixed-disk sdb --stick => stick: --stick needs a value
            verify-release -x => verify-release: unknown argument "-x"
            verify-release --list --list => verify-release: --list given twice
            verify-release a --list b -y -x => verify-release: unknown argument "-y"
            "#,
        );
    }

    /// Arguments that are empty, or hold spaces, control or non-ASCII
    /// characters.
    #[test]
    fn odd_arguments() {
        // autorewritten
        for (args, why) in [
            (&[""][..], r#"unknown command """#),
            (&["stick repair"], r#"unknown command "stick repair""#),
            (&[" run"], r#"unknown command " run""#),
            (&["é\n\u{1b}"], r#"unknown command "é\n\u{1b}""#),
            (&["--help", ""], r#"--help: unexpected argument """#),
            (&["run", ""], r#"run: unknown argument """#),
            (&["run", "--json "], r#"run: unknown argument "--json ""#),
            (
                &["stick", " repair"],
                r#"stick: unknown argument " repair""#,
            ),
            (&["check", "ü\t\""], r#"check: unknown argument "ü\t\"""#),
            // These two texts give the argument as it is.
            (
                &["stick", "--allow-fixed-disk", "é\n"],
                "--allow-fixed-disk é\n: a disk's /dev path",
            ),
            (
                &["status", "--json=é\n"],
                "--json=é\n: this bko-backup writes schema 1 of its JSON documents only",
            ),
        ] {
            assert_eq!(parse_args(args), Err(why.to_string()), "{args:?}");
        }

        for answers in [" ", " é\n"] {
            assert_eq!(
                parse_args(&["setup", "--answers", answers]),
                Ok(Command::Setup {
                    answers: Some(answers.into()),
                    new_id: false
                }),
                "{answers:?}"
            );
        }
        for (manifest, files) in [("", ["a b", ""]), (" -x", ["", "b"])] {
            assert_eq!(
                parse_args(&["verify-release", manifest, files[0], files[1]]),
                Ok(Command::VerifyRelease {
                    manifest: manifest.into(),
                    files: files.map(str::to_string).to_vec(),
                    older: false,
                    list: false
                }),
                "{manifest:?} {files:?}"
            );
        }
    }

    /// The commands of the usage, each with what it must have after it
    /// (" MANIFEST") and what it may have ("--stick ID").
    fn usage_commands() -> Vec<(&'static str, String, Vec<&'static str>)> {
        // autorewritten
        USAGE
            .lines()
            .filter_map(|line| line.strip_prefix("  bko-backup "))
            .map(|line| {
                // What the command does stands after three spaces.
                let synopsis = line.split("   ").next().unwrap();
                let mut parts = synopsis.split(" [");
                let cmd = parts.next().unwrap();
                let (mut must, mut may) = (String::new(), Vec::new());
                for part in parts {
                    let (option, after) = part.split_once(']').unwrap();
                    // (Of several only one can be given.)
                    may.extend(option.split(" | "));
                    must += after;
                }
                (cmd, must, may)
            })
            .collect()
    }

    #[test]
    fn usage_lists_every_command() {
        // autorewritten
        let commands: Vec<String> = usage_commands()
            .iter()
            .map(|(cmd, must, _)| format!("{cmd}{must}"))
            .collect();
        assert_eq!(
            commands,
            [
                "setup",
                "run",
                "status",
                "stick",
                "stick repair",
                "stick write IMAGE",
                "stick update",
                "check",
                "prune",
                "verify-release MANIFEST",
                "install",
                "--version",
                "--help",
            ]
        );
        // Scripts rely on these numbers.
        assert!(
            USAGE.ends_with(
                "
Exit status: 0 checked; 1 failed; 2 bad arguments or config; 3 refused;
4 deferred; 5 checked but partial; 6 repository damaged.
"
            ),
            "{USAGE}"
        );
    }

    /// Each command takes the flags the usage names for it, each once, and
    /// no other command's.
    #[test]
    fn commands_take_the_flags_of_the_usage() {
        // autorewritten
        let flags = [
            "--answers FILE",
            "--new-id",
            "--dry-run",
            "--json",
            "--no-stick",
            "--stick ID",
            "--allow-fixed-disk /dev/X",
            "--manifest FILE",
            "--device /dev/X",
            "--sha256 SUM",
            "--serial SERIAL",
            "--full",
            "--repair",
            "--older",
            "--list",
            "--switch",
        ];
        for (cmd, must, may) in usage_commands() {
            let with = |flags: &str| match cmd {
                // Its image stands last.
                "stick write" => format!("{cmd} {flags}{must}"),
                "stick update" => {
                    let sum = "0a".repeat(32);
                    format!("{cmd} {} IMAGE", flags.replace("SUM", &sum))
                }
                _ => format!("{cmd}{must} {flags}"),
            };
            let bare = p(&with(""));
            assert!(bare.is_ok(), "{cmd}{must}: {bare:?}");
            // (`--sha256` only without `--manifest`; IMAGE is there already.)
            let some = may
                .iter()
                .filter(|f| !matches!(**f, "--sha256 SUM" | "IMAGE"));
            let all = with(&some.copied().collect::<Vec<_>>().join(" "));
            assert!(p(&all).is_ok(), "{all}");
            for flag in flags {
                let name = flag.split(' ').next().unwrap();
                let line = with(flag);
                let got = p(&line);
                if may.contains(&flag) {
                    assert!(got.is_ok() && got != bare, "{line}: {got:?}");
                    let why = format!("{cmd}: {name} given twice");
                    let twice = with(&format!("{flag} {flag}"));
                    assert_eq!(p(&twice), Err(why), "{twice}");
                } else {
                    let what = if cmd == "--help" {
                        "unexpected"
                    } else {
                        "unknown"
                    };
                    let why = format!("{cmd}: {what} argument {name:?}");
                    assert_eq!(got, Err(why), "{line}");
                }
            }
        }
    }
}
