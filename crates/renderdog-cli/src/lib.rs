//! Zero-compile, persistent-session RenderDoc CLI (`renderdog`) library entrypoint
//! and NDJSON-RPC [`protocol`] definitions.
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg",
    html_favicon_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg"
)]
#![warn(missing_docs)]

mod assert_cmd;
mod capture;
mod cli;
mod daemon;
mod diff;
mod doctor;
mod embed;
mod format;
pub mod protocol;
mod toolchain;

use clap::Parser;
use cli::{Cli, Command};
use daemon::Manager;
use serde_json::Value;
use std::process::ExitCode;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn execute(cli: &Cli) -> Result<(Value, bool)> {
    let manager = || Manager::new(&cli.options);
    let result = match &cli.command {
        Command::Doctor => doctor::run(cli.options.quiet)?,
        Command::Thumb { rdc, output } => capture::thumb(rdc, output)?,
        Command::Ui { rdc } => capture::ui(rdc)?,
        Command::Capture(args) => capture::run(&manager()?, args)?,
        Command::Sessions => manager()?.sessions()?,
        Command::Close { all } => manager()?.close(*all)?,
        Command::Open { rdc } => manager()?.open(Some(rdc), false, false)?.summary(),
        Command::Replay(cmd) => {
            let (method, params) = cmd.request()?;
            let manager = manager()?;
            let session = manager.open(None, method == protocol::methods::EVAL, false)?;
            manager.rpc(&session, method, params)?
        }
        Command::Assert(args) => return assert_cmd::run(&manager()?, args),
        Command::Diff(args) => return diff::run(&manager()?, args),
    };
    Ok((result, true))
}
fn finish(result: Result<bool>) -> ExitCode {
    let code = match result {
        Ok(true) => protocol::EXIT_OK,
        Ok(false) => protocol::EXIT_ASSERT_OR_DIFF_FAILED,
        Err(e) => {
            eprintln!("error: {e}");
            protocol::EXIT_ERROR
        }
    };
    ExitCode::from(code as u8)
}

/// Parses CLI arguments from the process environment, executes the requested command,
/// writes formatted output to `stdout` (or diagnostics to `stderr`), and returns a
/// Unix/diff-compatible [`ExitCode`] (`0` = ok/pass, `1` = assert/diff mismatch, `2` = error).
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    finish(execute(&cli).and_then(|(value, pass)| {
        format::print(
            &value,
            cli.options.json,
            matches!(cli.command, Command::Doctor),
        )?;
        Ok(pass)
    }))
}
