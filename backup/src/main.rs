//! bko-backup's program: lib.rs does the work.

use std::ffi::OsString;
use std::process::ExitCode;

use bko_backup::api::write_stderr;
use bko_backup::exit::Exit;

fn main() -> ExitCode {
    // autorewritten
    let args: Result<Vec<String>, OsString> = std::env::args_os()
        .skip(1)
        .map(OsString::into_string)
        .collect();
    ExitCode::from(match args {
        Ok(args) => bko_backup::main(&args),
        Err(bad) => {
            write_stderr(&format!(
                "bko-backup: an argument that isn't UTF-8: {}\n",
                bad.display()
            ));
            Exit::Usage.code()
        }
    })
}
