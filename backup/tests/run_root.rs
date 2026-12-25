//! As root only, on a machine where bko-backup isn't set up: `run`'s first
//! steps go lock, namespace, state, in that order.  A held lock stops the
//! run (exit 4) before the namespace; without it the run enters the
//! namespace, then stops at the missing state (exit 2).

#![cfg(target_os = "linux")]

use bko_backup::run::live::System;
use bko_backup::setup::SetupHost;
use bko_backup::{lock, ns, state};
use std::path::Path;
use std::process::Command;

fn run() -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_bko-backup"))
        .args(["run", "--dry-run"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    (out.status.code().unwrap_or(-1), err)
}

#[test]
fn lock_then_namespace_then_state() {
    if bko_holt::sys::euid() != 0 || Path::new(state::STATE_DIR).exists() {
        return;
    }
    let lock_dir_made = !Path::new(lock::LOCK_DIR).exists();
    let run_dir_made = !Path::new(ns::RUN_DIR).exists();

    let held = lock::take(Path::new(lock::LOCK_DIR), lock::LOCK_FILE)
        .unwrap()
        .unwrap();
    let busy = run();
    // `status` asks who holds it.
    let holder = System::default().lock_holder();
    drop(held);
    let none = System::default().lock_holder();
    let free = run();

    if lock_dir_made {
        let _ = std::fs::remove_file(Path::new(lock::LOCK_DIR).join(lock::LOCK_FILE));
        let _ = std::fs::remove_dir(lock::LOCK_DIR);
    }
    if run_dir_made {
        let _ = std::fs::remove_dir(ns::RUN_DIR);
    }

    assert_eq!(holder, Some(i64::from(std::process::id())));
    assert_eq!(none, None);
    assert_eq!(busy.0, 4, "{}", busy.1);
    assert!(!busy.1.contains("mount namespace"), "{}", busy.1);
    assert_eq!(free.0, 2, "{}", free.1);
    let ns_at = free
        .1
        .find("in a private mount namespace")
        .unwrap_or_else(|| panic!("{}", free.1));
    let state_at = free
        .1
        .find("not set up")
        .or_else(|| free.1.find("no state"));
    assert!(state_at.is_some_and(|s| s > ns_at), "{}", free.1);
}
