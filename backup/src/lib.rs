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
        api::write_stdout(&api::error_doc(stop));
    }
    stop.exit.code()
}

/// Does what CMD asks, its answer on standard output: the exit status.  An
/// `Err` is still to be said (`stopped`); a backup says its own (`back_up`).
/// Each `Report` is closed by then, with the log it may hold open.
fn carry_out(cmd: Command) -> Result<Exit, Stop> {
    // autorewritten
    use run::report::Report;

    match cmd {
        Command::Help => api::write_stdout(cli::USAGE),
        Command::Version { json: true } => api::write_stdout(&api::api_doc()),
        Command::Version { json: false } => {
            api::write_stdout(&format!("bko-backup {}\n", api::VERSION));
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
            api::write_stdout(&if json {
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
            // Not `write_stdout`: a script must learn that it got a part.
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
    if json {
        api::write_stdout(&api::line(&run::report::run_doc(&rep, &done)));
    }
    run::decide::exit_of(&done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn bad_arguments_are_2() {
        assert_eq!(main(&args("")), 2);
        assert_eq!(main(&args("run --bogus")), 2);
        assert_eq!(main(&args("status --json=9")), 2);
    }

    /// The table reader bko-holt's `ZimaOS` dump runs as this program again
    /// answers as `bko-holt zimaos-read-gpt` does.
    #[test]
    fn zimaos_read_gpt_is_bko_holts() {
        assert_eq!(main(&args("zimaos-read-gpt")), 2);
        assert_eq!(main(&args("zimaos-read-gpt /dev/null 513")), 2);
        assert_eq!(main(&args("zimaos-read-gpt /nonexistent/disk 512")), 0);
    }

    #[test]
    fn version_and_help() {
        assert_eq!(main(&args("--version")), 0);
        assert_eq!(main(&args("--version --json")), 0);
        assert_eq!(main(&args("--help")), 0);
    }

    /// A run as another user than root stops before the lock, off Linux
    /// before anything: refused (exit 3) either way, and nothing is made.
    #[test]
    fn run_needs_linux_and_root() {
        if bko_holt::sys::euid() == 0 {
            return;
        }
        assert_eq!(main(&args("run --dry-run")), 3);
        assert_eq!(main(&args("run --json")), 3);
        assert_eq!(main(&args("check --repair")), 3);
        assert_eq!(main(&args("prune")), 3);
        assert_eq!(main(&args("prune --dry-run")), 3);
        assert_eq!(main(&args("status")), 3);
        assert_eq!(main(&args("status --json")), 3);
        assert_eq!(main(&args("stick")), 3);
        assert_eq!(main(&args("stick repair")), 3);
        assert_eq!(main(&args("verify-release latest.json")), 3);
        assert_eq!(main(&args("install")), 3);
        assert_eq!(main(&args("install --switch")), 3);
        // An answers file is read first: a missing one is a usage error.
        let want = if cfg!(target_os = "linux") { 2 } else { 3 };
        assert_eq!(
            main(&args("setup --answers /nonexistent/answers.json")),
            want
        );
        // Each of them turned core files off first, for good.
        if let Ok(l) = std::fs::read_to_string("/proc/self/limits") {
            let core = l.lines().find(|l| l.starts_with("Max core file size"));
            let nums: Vec<&str> = core.unwrap_or("").split_whitespace().skip(4).collect();
            assert_eq!(nums[..2], ["0", "0"], "{core:?}");
        }
    }
}
