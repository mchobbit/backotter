//! bko-backup's program: lib.rs does the work.

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = Vec::new();
    for a in std::env::args_os().skip(1) {
        match a.into_string() {
            Ok(s) => args.push(s),
            Err(a) => {
                bko_backup::api::write_stderr(&format!(
                    "bko-backup: an argument that isn't UTF-8: {}\n",
                    a.to_string_lossy()
                ));
                return ExitCode::from(2);
            }
        }
    }
    ExitCode::from(bko_backup::main(&args))
}
