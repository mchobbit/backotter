//! bko-backup: backs up the running Linux system with rustic-bko, its disk
//! layout (`bko-holt dump`) in each snapshot, for bko-rescue to restore
//! (docs/design/bko-backup.md; the BB numbers are its build steps, the DI
//! ones those of docs/design/distribution.md).
//!
//! Built so far:
//!
//! - BB1: the command line (cli.rs), the exit statuses, config and state
//!   files, the install ID, the run lock, the private mount namespace, and
//!   `--version --json` (api.rs);
//! - BB2: the rustic-bko driver (rustic/);
//! - BB3: system.json, `snapshot_root`, `sequence` and `layouts_since`
//!   (system.rs, rootmeta.rs);
//! - BB4: the local store's files and the runs' log folders (store.rs);
//! - BB5: the live tree and its coverage checks (tree/), the systems
//!   refused in v1 (special.rs), the sweep of a killed run's snapshots
//!   (sweep.rs), and the system's own tools they run (tool.rs);
//! - BB6: the run sequence, `check` and `check --repair` (run/);
//! - BB7: `setup` and `status` (setup/, status.rs);
//! - BB8: the snapshots (btrfs, ZFS, LVM), the listings and layout
//!   comparisons around them and the capture table (snap/);
//! - BB9: database hooks and the warning for a database no hook covers
//!   (hook/);
//! - BB10: the rescue stick: finding it, writing it after each pass, `stick`
//!   and `stick repair` (stick/);
//! - BB11: the keep policy, forget and prune (run/forget.rs), and `prune`
//!   as a command (run/prune.rs);
//! - BB12: a rest-server's login (rustic/, `Repo::RestLogin`);
//! - DI1: which of its two folders the bundle is taken from (run/place.rs),
//!   and its bko-holt and rustic-bko started from checked copies
//!   (program.rs);
//! - DI3: `verify-release`, the check of a downloaded release (release/);
//! - DI4: `install`, a tarball's bundle put in its place without setup
//!   (`setup/place_only.rs`).

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

pub mod api;
pub mod cli;
pub mod config;
pub mod drive;
pub mod exit;
pub mod hook;
pub mod installid;
pub mod lock;
pub mod ns;
pub mod program;
pub mod release;
pub mod rootmeta;
pub mod run;
pub mod rustic;
pub mod setup;
pub mod snap;
pub mod special;
pub mod state;
pub mod status;
pub mod stick;
pub mod store;
pub mod sweep;
pub mod system;
pub mod tool;
pub mod tree;

use cli::Command;
use exit::{Exit, Stop};

/// Turns core files off for this process and its children, unless CMD only
/// tells of the program itself: their memory, and rustic-bko's
/// environment, hold passwords.
fn no_cores(cmd: &Command) {
    if !matches!(cmd, Command::Help | Command::Version { .. }) {
        bko_holt::sys::no_core_dumps();
    }
}

/// The program: ARGS without its name; the exit status.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    // bko-holt's dump of a ZimaOS system's disks (`dump --disk`, which
    // `bko_holt::dump_layout` runs in-process here too) reads each disk's
    // table in a process of its own: this program again, by
    // /proc/self/exe, as `zimaos-read-gpt DEVICE SS` (holt/src/zimaos.rs
    // `read_command`).  Not a command of bko-backup's: not in the usage.
    if let Some((first, rest)) = args.split_first()
        && first == bko_holt::zimaos::READ_GPT
    {
        return bko_holt::zimaos::read_gpt_main(rest);
    }
    // Asked for even on a line that doesn't parse: a caller that reads JSON
    // gets its error document.
    let json = args.iter().any(|a| api::is_json_flag(a));
    let cmd = match cli::parse(args) {
        Ok(cmd) => cmd,
        Err(why) => {
            let stop = Stop::new(Exit::Usage, "bad_args", why);
            return stopped(&stop, &format!("\n{}\n", cli::USAGE), json);
        }
    };
    no_cores(&cmd);
    match carry_out(cmd) {
        Ok(exit) => exit.code(),
        Err(stop) => stopped(&stop, "", json),
    }
}

/// Tells why the program stopped: STOP's line, then MORE, on standard error
/// in one write; with JSON the error document on standard output.  The exit
/// status.
fn stopped(stop: &Stop, more: &str, json: bool) -> u8 {
    api::write_stderr(&format!("bko-backup: {}\n{more}", stop.text));
    if json {
        answer(&api::error_doc(stop), stop.exit, "");
    }
    stop.exit.code()
}

/// Writes TEXT, a command's answer, on standard output.  EXIT is the exit
/// status it ends with, and what this gives.  But when TEXT couldn't be
/// written whole, that is said on standard error, after DID (what the command
/// did all the same, if anything), and 0 becomes 1: who reads the answer must
/// not take a part of it, or nothing, for all of it.
fn answer(text: &str, exit: Exit, did: &str) -> Exit {
    let Err(e) = api::write_stdout(text) else {
        return exit;
    };
    api::write_stderr(&format!("bko-backup: {did}standard output: {e}\n"));
    match exit {
        Exit::Checked => Exit::Failed,
        other => other,
    }
}

/// Does what CMD asks, its answer on standard output: the exit status.  An
/// `Err` is still to be said (`stopped`); a backup says its own (`back_up`).
/// Each `Report` is closed by then, with the log it may hold open.
fn carry_out(cmd: Command) -> Result<Exit, Stop> {
    // autorewritten
    use run::report::Report;

    let tell = |text: &str| Ok(answer(text, Exit::Checked, ""));
    match cmd {
        Command::Help => return tell(cli::USAGE),
        Command::Version { json: true } => return tell(&api::api_doc()),
        Command::Version { json: false } => {
            return tell(&format!("bko-backup {}\n", api::VERSION));
        }
        Command::Setup { answers, new_id } => {
            let mut rep = Report::default();
            let options = setup::Options { new_id };
            let done = setup::on_this_machine(answers.as_deref(), &options, &mut rep)?;
            if done.first_run {
                // The lock was released with setup's host: the run takes
                // its own.
                return Ok(back_up(run::Options::default(), false));
            }
        }
        Command::Run {
            json,
            dry_run,
            no_stick,
        } => return Ok(back_up(run::Options { dry_run, no_stick }, json)),
        Command::Status { json } => {
            let s = status::on_this_machine()?;
            return tell(&if json {
                api::line(&status::doc(&s))
            } else {
                status::human(&s)
            });
        }
        Command::Stick {
            stick,
            allow_fixed_disk,
        } => {
            let ask = stick::find::Ask {
                stick,
                allow_fixed: allow_fixed_disk,
            };
            stick::cmd::stick_this_machine(&ask, &mut Report::default())?;
        }
        Command::StickRepair { stick } => {
            stick::cmd::repair_this_machine(stick.as_deref(), &mut Report::default())?;
        }
        Command::StickWrite {
            image,
            manifest,
            device,
        } => {
            let ask = stick::image::Ask {
                image: image.into(),
                manifest: manifest.map(Into::into),
                device,
            };
            return stick::image::write_this_machine(&ask, &mut Report::default());
        }
        Command::StickUpdate {
            serial,
            image,
            manifest,
            sha256,
        } => {
            let ask = stick::renew::Ask {
                serial,
                image: image.map(Into::into),
                manifest: manifest.map(Into::into),
                sha256,
            };
            return stick::renew::renew_this_machine(&ask, &mut Report::default());
        }
        Command::Check { full, repair } => {
            run::check_this_machine(full, repair, &mut Report::default())?;
        }
        Command::Prune { dry_run } => run::prune_this_machine(dry_run, &mut Report::default())?,
        Command::VerifyRelease {
            manifest,
            files,
            older,
            list,
        } => {
            let ask = release::Ask {
                manifest: manifest.into(),
                files: files.into_iter().map(Into::into).collect(),
                older,
                list,
            };
            let text = release::verify(&ask, &release::Here::this_machine()?)?;
            // Not `tell`: it has its own words for an answer cut short.
            release::answer(&mut std::io::stdout().lock(), &text)?;
        }
        Command::Install { switch } => {
            setup::place_only::on_this_machine(switch, &mut Report::default())?;
        }
    }
    Ok(Exit::Checked)
}

/// One backup, as O says; with JSON its result document on standard output.
/// On Linux a run says itself why it stopped (run/mod.rs `finish`); off it,
/// where there are no backups, only the document does.  So only the exit
/// status is left to give.
fn back_up(o: run::Options, json: bool) -> Exit {
    let mut rep = run::report::Report::default();
    let done = run::on_this_machine(&o, &mut rep);
    let exit = run::decide::exit_of(&done);
    if json {
        return answer_run(&rep, &done, exit);
    }
    exit
}

/// `answer` with the document of a run that ended DONE.  A lost document
/// doesn't undo the backup, and exit 1 is a failed run's too: so what was
/// done is said with it.
fn answer_run(rep: &run::report::Report, done: &Result<usize, Stop>, exit: Exit) -> Exit {
    let did = match done {
        Ok(_) if rep.dry_run => {
            "the dry run's checks passed, but its JSON document couldn't be written: "
        }
        Ok(_) => "the backup was made and checked, but its JSON document couldn't be written: ",
        Err(_) => "", // The run has said why.
    };
    answer(&api::line(&run::report::run_doc(rep, done)), exit, did)
}

#[cfg(test)]
mod tests {
    use super::*;
    use run::report::{Report, run_doc};
    use std::process::{Command as Process, Stdio};

    /// Set in a process that `child_of` made: `main`'s arguments, as `args`
    /// takes them.
    const LINE: &str = "BKO_BACKUP_TEST_MAIN_LINE";
    /// With `LINE`: what the child's standard output is while `main` runs,
    /// `/dev/full` or `GONE`.
    const OUTPUT: &str = "BKO_BACKUP_TEST_MAIN_OUTPUT";
    /// A pipe without a reader.
    const GONE: &str = "gone";
    /// Before and after what `main` writes, in a child's standard output.
    const MARK: char = '\u{2}';

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    /// Process PID's soft and hard limit on a core file's size ("self": this
    /// one's); empty where there is no /proc.
    fn core_limits(pid: &str) -> String {
        // autorewritten
        let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap_or_default();
        let core = limits.lines().find(|l| l.starts_with("Max core file size"));
        let numbers: Vec<&str> = core
            .unwrap_or_default()
            .split_whitespace()
            .skip(4)
            .take(2)
            .collect();
        numbers.join(" ")
    }

    /// `main` itself, on the process's own standard output and error, its
    /// status the process's.
    #[test]
    #[ignore = "a helper: the process of a child_of"]
    fn child() {
        // autorewritten
        let Ok(line) = std::env::var(LINE) else {
            return;
        };
        let before = core_limits("self");
        // What libtest has written so far goes out apart from the mark.
        api::write_stdout("").unwrap();
        api::write_stdout(&MARK.to_string()).unwrap();
        #[cfg(target_os = "linux")]
        if let Ok(output) = std::env::var(OUTPUT) {
            // Not before: libtest wouldn't start without its own output.
            output_to(&output);
        }
        // A run only gets to its end as root: such an end is made up.
        let code = match line.strip_prefix("ended ") {
            Some(how) => {
                let mut rep = Report::default();
                rep.dry_run = how == "dry";
                let done = Ok(usize::from(how == "partial"));
                answer_run(&rep, &done, run::decide::exit_of(&done)).code()
            }
            None => main(&args(&line)),
        };
        let _ = api::write_stdout(&format!("{MARK}{before}{MARK}{}", core_limits("self")));
        std::process::exit(code.into());
    }

    /// Makes OUTPUT, as `OUTPUT` has it, this process's standard output.
    #[cfg(target_os = "linux")]
    fn output_to(output: &str) {
        use std::os::fd::{AsRawFd, OwnedFd};
        // SAFETY: dup2(2)'s signature.
        unsafe extern "C" {
            fn dup2(old: std::os::raw::c_int, new: std::os::raw::c_int) -> std::os::raw::c_int;
        }
        let to: OwnedFd = if output == GONE {
            std::io::pipe().unwrap().1.into()
        } else {
            let file = std::fs::File::options().write(true).open(output);
            file.unwrap().into()
        };
        // SAFETY: the descriptor is open; what standard output was before
        // isn't used any more.
        assert_eq!(unsafe { dup2(to.as_raw_fd(), 1) }, 1);
    }

    /// This test program again, for `child` alone, with LINE's arguments.
    /// (`main` writes past libtest's capture, and turns core files off for
    /// good: never called in the tests' own process.)
    fn child_of(line: &str) -> Process {
        let (_, module) = module_path!().split_once("::").unwrap();
        let mut c = Process::new(std::env::current_exe().unwrap());
        c.args(["--exact", &format!("{module}::child"), "--ignored"])
            .args(["--nocapture", "--test-threads", "1"])
            .env(LINE, line)
            .stdin(Stdio::null());
        c
    }

    /// What `main` did with a command line.
    struct Ran {
        code: i32,
        out: String,
        err: String,
        /// `core_limits` before and after it.
        core: [String; 2],
    }

    fn ran(line: &str) -> Ran {
        // autorewritten
        let o = child_of(line).output().unwrap();
        let text = String::from_utf8(o.stdout).unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        let parts: Vec<&str> = text.split(MARK).collect();
        let [_, out, before, after] = parts[..] else {
            panic!("{line}: {text:?}\n{err}");
        };
        Ran {
            code: o.status.code().unwrap(),
            out: undated(out),
            err,
            core: [before.into(), after.into()],
        }
    }

    /// TEXT without the time a JSON document in it was made.
    fn undated(text: &str) -> String {
        let key = "\"generated\":\"";
        let Some((before, rest)) = text.split_once(key) else {
            return text.into();
        };
        let (_, after) = rest.split_once('"').unwrap();
        format!("{before}{key}\"{after}")
    }

    /// LINE only tells something: OUT on standard output, exit 0, and core
    /// files left as they were.
    fn tells(line: &str, out: &str) {
        let r = ran(line);
        assert_eq!((r.code, r.err.as_str()), (0, ""), "{line}");
        assert_eq!(r.out, undated(out), "{line}");
        assert_eq!(r.core[0], r.core[1], "{line}");
    }

    /// LINE did as a command that ended with CODE after it wrote ERR and OUT,
    /// core files turned off first, for good.
    fn ends(line: &str, code: u8, err: &str, out: &str) {
        let r = ran(line);
        assert_eq!((r.code, r.err.as_str()), (code.into(), err), "{line}");
        assert_eq!(r.out, undated(out), "{line}");
        if !r.core[0].is_empty() {
            assert_eq!(r.core[1], "0 0", "{line}");
        }
    }

    #[test]
    fn version_and_help() {
        // autorewritten
        for line in ["--help", "-h"] {
            tells(line, cli::USAGE);
        }
        for line in ["--version", "-V"] {
            tells(line, &format!("bko-backup {}\n", api::VERSION));
        }
        for line in ["--version --json", "-V --json=1"] {
            tells(line, &api::api_doc());
        }
    }

    /// Exit 2: the reason and the usage on standard error, and the error
    /// document where any argument asks for JSON.
    #[test]
    fn bad_arguments_are_2() {
        // autorewritten
        for (line, json) in [
            ("", false),
            ("backup", false),
            ("run --bogus", false),
            ("run --jsonx", false),
            ("run zimaos-read-gpt", false),
            ("--help me", false),
            ("stick --stick", false),
            ("--json", true),
            ("run --bogus --json", true),
            ("status --json=9", true),
            ("check --json", true),
            ("--version --json=x", true),
        ] {
            let r = ran(line);
            let why = cli::parse(&args(line)).unwrap_err();
            let err = format!("bko-backup: {why}\n\n{}\n", cli::USAGE);
            assert_eq!((r.code, r.err), (2, err), "{line}");
            let stop = Stop::new(Exit::Usage, "bad_args", why);
            let doc = if json {
                api::error_doc(&stop)
            } else {
                String::new()
            };
            assert_eq!(r.out, undated(&doc), "{line}");
            assert_eq!(r.core[0], r.core[1], "{line}");
        }
    }

    /// The table reader bko-holt's `ZimaOS` dump runs as this program again
    /// answers as `bko-holt zimaos-read-gpt` does.
    #[test]
    fn zimaos_read_gpt_is_bko_holts() {
        // autorewritten
        use bko_holt::zimaos::{answer_text, table_at};
        let usage = "usage: bko-holt zimaos-read-gpt DEVICE SECTOR-SIZE\n";
        for (line, err) in [
            ("zimaos-read-gpt", usage),
            ("zimaos-read-gpt --json", usage),
            ("zimaos-read-gpt /dev/null", usage),
            ("zimaos-read-gpt /dev/null 512 --json", usage),
            (
                "zimaos-read-gpt /dev/null 513",
                "bko-holt zimaos-read-gpt: bad sector size \"513\"\n",
            ),
        ] {
            let r = ran(line);
            assert_eq!((r.code, r.err.as_str()), (2, err), "{line}");
            assert_eq!(r.out, "", "{line}");
        }
        for disk in ["/nonexistent/disk", "/dev/null"] {
            let answer = answer_text(&table_at(disk.as_ref(), 512));
            assert!(answer.ends_with("zimaos-read-gpt done\n"), "{answer}");
            tells(&format!("zimaos-read-gpt {disk} 512"), &answer);
        }
    }

    /// A command as another user than root stops before the lock, off Linux
    /// before anything: refused (exit 3) either way, and nothing is made.
    /// `main` says what the command's own function gives, once.
    #[test]
    fn commands_need_linux_and_root() {
        // autorewritten
        if bko_holt::sys::euid() == 0 {
            return;
        }
        let rep = &mut Report::default();
        let ask = stick::find::Ask {
            stick: None,
            allow_fixed: None,
        };
        let check = run::check_this_machine(false, true, rep).unwrap_err();
        let prune = run::prune_this_machine(true, rep).unwrap_err();
        let status = status::on_this_machine().err().unwrap();
        let stick = stick::cmd::stick_this_machine(&ask, rep).unwrap_err();
        let repair = stick::cmd::repair_this_machine(None, rep).unwrap_err();
        let release = release::Here::this_machine().err().unwrap();
        let install = setup::place_only::on_this_machine(false, rep).unwrap_err();
        if cfg!(target_os = "linux") {
            assert_eq!(status.text, "run it as root");
        }
        for (line, stop) in [
            ("check", &check),
            ("check --full", &check),
            ("check --repair", &check),
            ("prune", &prune),
            ("prune --dry-run", &prune),
            ("status", &status),
            ("stick", &stick),
            ("stick --stick 12 --allow-fixed-disk /dev/null", &stick),
            ("stick repair", &repair),
            ("stick repair --stick 12", &repair),
            ("verify-release latest.json", &release),
            ("verify-release --list --older latest.json a.deb", &release),
            ("install", &install),
            ("install --switch", &install),
        ] {
            ends(line, 3, &format!("bko-backup: {}\n", stop.text), "");
        }
        let said = format!("bko-backup: {}\n", status.text);
        ends("status --json", 3, &said, &api::error_doc(&status));
    }

    /// An answers file is read first: a missing one is a usage error.
    #[test]
    fn setup_reads_its_answers_first() {
        // autorewritten
        if bko_holt::sys::euid() == 0 {
            return;
        }
        let file = "/nonexistent/answers.json";
        let options = setup::Options { new_id: false };
        let stop =
            setup::on_this_machine(Some(file), &options, &mut Report::default()).unwrap_err();
        let want = if cfg!(target_os = "linux") { 2 } else { 3 };
        let said = format!("bko-backup: {}\n", stop.text);
        ends(&format!("setup --answers {file}"), want, &said, "");
        ends(&format!("setup --new-id --answers {file}"), want, &said, "");
    }

    /// A run says itself why it stopped, on Linux (elsewhere nothing does):
    /// `main` doesn't again, and its document is the run's, never the error
    /// document.
    #[test]
    fn a_run_tells_of_itself() {
        // autorewritten
        if bko_holt::sys::euid() == 0 {
            return;
        }
        let linux = cfg!(target_os = "linux");
        let (err, code, text) = if linux {
            ("bko-backup: run it as root\n", "not_root", "run it as root")
        } else {
            let text = "backs up a running Linux system only";
            ("", "not_linux", text)
        };
        let done = Err(Stop::new(Exit::Refused, code, text));
        for (line, json, dry_run) in [
            ("run", false, false),
            ("run --dry-run", false, true),
            ("run --no-stick", false, false),
            ("run --json", true, false),
            ("run --json=1 --no-stick", true, false),
            ("run --json --dry-run", true, true),
        ] {
            let mut rep = Report::default();
            rep.dry_run = dry_run && linux;
            let doc = if json {
                api::line(&run_doc(&rep, &done))
            } else {
                String::new()
            };
            ends(line, 3, err, &doc);
        }
    }

    /// Core files are off before a command does anything: here setup waits
    /// for its answers.
    #[cfg(target_os = "linux")]
    #[test]
    fn core_files_go_first() {
        // autorewritten
        use std::fs::File;
        if bko_holt::sys::euid() == 0 {
            return;
        }
        let t = bko_holt::testutil::TempDir::new("bkob-main");
        let fifo = t.path().join("answers.json");
        // Setup takes no answers others can write: it wouldn't wait for them.
        let mut mkfifo = Process::new("mkfifo");
        let made = mkfifo.args(["-m", "600"]).arg(&fifo).status().unwrap();
        assert!(made.success());
        let mut setup = child_of(&format!("setup --answers {}", fifo.display()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = setup.id().to_string();
        let same = fifo.clone();
        let ended = std::thread::spawn(move || {
            let status = setup.wait().unwrap();
            // Had it never read its answers, the open below would wait on.
            let end = File::options().read(true).write(true).open(same);
            (status, end)
        });
        // Waits until setup opens it, which then waits for what it says.
        let answers = File::options().write(true).open(&fifo).unwrap();
        let limits = core_limits(&pid);
        // Opened once more, it would wait for ever.
        std::fs::remove_file(&fifo).unwrap();
        drop(answers);
        assert_eq!(ended.join().unwrap().0.code(), Some(2));
        assert_eq!(limits, "0 0");
    }

    /// Standard error that can't be written changes neither the document nor
    /// the exit status.
    #[cfg(target_os = "linux")]
    #[test]
    fn standard_error_may_be_full() {
        let full = std::fs::File::options().write(true).open("/dev/full");
        let line = "run --bogus --json";
        let o = child_of(line).stderr(full.unwrap()).output().unwrap();
        assert_eq!(o.status.code(), Some(2));
        let out = String::from_utf8(o.stdout).unwrap();
        assert_eq!(undated(out.split(MARK).nth(1).unwrap()), ran(line).out);
    }

    /// An answer that is lost, on a full disk or to a closed pipe, is told on
    /// standard error, and exit 0 becomes 1; any other status stays.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_lost_answer_is_told() {
        let bogus = format!(
            "bko-backup: {}\n\n{}\n",
            cli::parse(&args("run --bogus --json")).unwrap_err(),
            cli::USAGE
        );
        let but = "but its JSON document couldn't be written: ";
        let made = format!("bko-backup: the backup was made and checked, {but}");
        let dry = format!("bko-backup: the dry run's checks passed, {but}");
        let not_root = "bko-backup: run it as root\nbko-backup: ";
        let mut lines = vec![
            ("--help", 1, "bko-backup: ".to_string()),
            ("--version", 1, "bko-backup: ".into()),
            ("--version --json", 1, "bko-backup: ".into()),
            ("run --bogus --json", 2, bogus + "bko-backup: "),
            ("ended checked", 1, made.clone()),
            ("ended partial", 5, made),
            ("ended dry", 1, dry),
        ];
        if bko_holt::sys::euid() != 0 {
            lines.push(("status --json", 3, not_root.into()));
            lines.push(("run --json", 3, not_root.into()));
        }
        for (output, errno) in [("/dev/full", 28), (GONE, 32)] {
            if output != GONE && !std::path::Path::new(output).exists() {
                eprintln!("no {output}: not tested");
                continue;
            }
            let why = std::io::Error::from_raw_os_error(errno);
            for (line, code, said) in &lines {
                let o = child_of(line).env(OUTPUT, output).output().unwrap();
                let err = String::from_utf8(o.stderr).unwrap();
                let want = format!("{said}standard output: {why}\n");
                assert_eq!(
                    (o.status.code(), err),
                    (Some(*code), want),
                    "{line}, {output}"
                );
            }
        }
    }

    /// Each write LINE's `main` makes, in order, those on standard output and
    /// on standard error together: both are one datagram socket, which keeps
    /// them apart.
    #[cfg(target_os = "linux")]
    fn writes(line: &str) -> Vec<String> {
        // autorewritten
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixDatagram;
        let (ours, theirs) = UnixDatagram::pair().unwrap();
        let end = theirs.try_clone().unwrap();
        let mut child = child_of(line)
            .stdout(OwnedFd::from(theirs.try_clone().unwrap()))
            .stderr(OwnedFd::from(theirs))
            .spawn()
            .unwrap();
        // Read while it writes: a full socket would hold it up.  A datagram
        // socket has no end of file: an empty datagram stands for it.
        let ended = std::thread::spawn(move || {
            child.wait().unwrap();
            end.send(&[]).unwrap();
        });
        let mut all = Vec::new();
        let mut buf = vec![0; 1 << 16];
        loop {
            let n = ours.recv(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            all.push(String::from_utf8(buf[..n].to_vec()).unwrap());
        }
        ended.join().unwrap();
        let marks: Vec<usize> = (0..all.len())
            .filter(|&i| all[i].starts_with(MARK))
            .collect();
        let [first, last] = marks[..] else {
            panic!("{line}: {all:?}");
        };
        all[first + 1..last].iter().map(|w| undated(w)).collect()
    }

    /// One write a message, standard error's before the document.
    #[cfg(target_os = "linux")]
    #[test]
    fn one_write_each_errors_first() {
        // autorewritten
        let mut lines = vec![
            "--help",
            "--version",
            "--version --json",
            "run --bogus --json",
        ];
        if bko_holt::sys::euid() != 0 {
            lines.extend(["status", "status --json", "run --json"]);
        }
        for line in lines {
            let r = ran(line);
            let mut want = vec![r.err, r.out];
            want.retain(|w| !w.is_empty());
            assert_eq!(writes(line), want, "{line}");
        }
    }
}
