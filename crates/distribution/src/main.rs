//! Dispatch hosted SDK checks without building the producer's other commands.

use clap::Parser;
use sdk_distribution::HostedCommand;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Plan and dispatch hosted SDK distribution checks")]
struct Cli {
    #[command(subcommand)]
    command: HostedCommand,
}

fn main() -> ExitCode {
    match Cli::parse().command.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sdk-distribution: {error}");
            ExitCode::FAILURE
        }
    }
}
