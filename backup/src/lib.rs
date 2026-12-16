//! bko-backup: backs up the running Linux system with rustic-bko, its disk
//! layout (`bko-holt dump`) in each snapshot, for bko-rescue to restore
//! (docs/design/bko-backup.md).
//!
//! Built so far: the command line, the exit statuses, config and state
//! files, the install ID, the run lock, the private mount namespace, and
//! `--version --json` (BB1); the rustic-bko driver (BB2, rustic/);
//! system.json, `snapshot_root`, `sequence` and `layouts_since` (BB3,
//! system.rs and rootmeta.rs); the local store's files and the runs' log
//! folders (BB4, store.rs); the live tree, its coverage checks, the
//! systems refused in v1 and the sweep of a killed run's snapshots (BB5,
//! tree/, special.rs, sweep.rs, tool.rs).  No command calls BB3-BB5 yet
//! (the `proof` feature's test binary does, for the QEMU proof).  Every
//! other command, and a run past its first checks, exits 1 "not built
//! yet": nothing pretends to back up.

#![cfg_attr(not(test), warn(clippy::unwrap_used, clippy::expect_used))]

pub mod api;
pub mod cli;
pub mod config;
pub mod exit;
pub mod installid;
pub mod lock;
pub mod ns;
pub mod rootmeta;
pub mod run;
pub mod rustic;
pub mod special;
pub mod state;
pub mod store;
pub mod sweep;
pub mod system;
pub mod tool;
pub mod tree;

use cli::Command;
use exit::{Exit, Stop};

/// The program: ARGS without its name; the exit status.
pub fn main(args: &[String]) -> u8 {
    // bko-holt's dump of a ZimaOS system's disks (`dump --disk`, which
    // `bko_holt::dump_layout` runs in-process here too) reads each disk's
    // table in a process of its own: this program again, by
    // /proc/self/exe, as `zimaos-read-gpt DEVICE SS` (holt/src/zimaos.rs
    // `read_command`).  Not a command of bko-backup's: not in the usage.
    if args.first().map(String::as_str) == Some(bko_holt::zimaos::READ_GPT) {
        return bko_holt::zimaos::read_gpt_main(&args[1..]);
    }
    let json_asked = args.iter().any(|a| api::is_json_flag(a));
    let cmd = match cli::parse(args) {
        Ok(c) => c,
        Err(e) => {
            let stop = Stop::new(Exit::Usage, "bad_args", e);
            eprintln!("bko-backup: {}\n\n{}", stop.text, cli::USAGE);
            if json_asked {
                api::write_stdout(&api::error_doc(&stop));
            }
            return stop.exit.code();
        }
    };
    let (json, done) = match cmd {
        Command::Help => {
            api::write_stdout(cli::USAGE);
            return 0;
        }
        Command::Version { json: true } => {
            api::write_stdout(&api::api_doc());
            return 0;
        }
        Command::Version { json: false } => {
            api::write_stdout(&format!("bko-backup {}\n", api::VERSION));
            return 0;
        }
        Command::Setup { .. } => (false, Err(Stop::not_built("bko-backup setup", "BB7"))),
        Command::Run { json, .. } => {
            let mut say = |l: &str| eprintln!("bko-backup: {l}");
            let done = run::start(&mut say).and_then(|_started| {
                Err(Stop::not_built(
                    "the backup after the run's first checks",
                    "BB2 to BB11",
                ))
            });
            (json, done)
        }
        Command::Status { json } => (json, Err(Stop::not_built("bko-backup status", "BB7"))),
        Command::Stick { .. } => (false, Err(Stop::not_built("bko-backup stick", "BB10"))),
        Command::StickRepair { .. } => (
            false,
            Err(Stop::not_built("bko-backup stick repair", "BB10")),
        ),
        Command::Check { .. } => (false, Err(Stop::not_built("bko-backup check", "BB6"))),
    };
    match done {
        Ok(()) => 0,
        Err(stop) => {
            eprintln!("bko-backup: {}", stop.text);
            if json {
                api::write_stdout(&api::error_doc(&stop));
            }
            stop.exit.code()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn unbuilt_commands_fail() {
        for line in ["setup", "status", "stick", "stick repair", "check --full"] {
            assert_eq!(main(&args(line)), 1, "{line}");
        }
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
    }
}
