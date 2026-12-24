//! Helper shared by the `cli_*` tests, which spawn the real `s3rm` binary.

use clap::CommandFactory;
use std::process::Command;

/// Command for the `s3rm` binary that does not inherit the variables of the host that s3rm reads
/// or rejects (e.g. `WORKER_SIZE`, `FORCE`, `MAX_DELETE`), nor `AWS_PROFILE`. A test can still set
/// them with `Command::env`.
pub fn s3rm_command() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_s3rm"));
    command.env_remove("AWS_PROFILE");
    // The variables have the same names as the options.
    for arg in s3rm_rs::CLIArgs::command().get_arguments() {
        if let Some(long) = arg.get_long() {
            command.env_remove(long.to_ascii_uppercase().replace('-', "_"));
        }
    }
    command
}
