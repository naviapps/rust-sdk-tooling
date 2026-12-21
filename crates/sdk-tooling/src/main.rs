//! Developer commands for a Rust SDK checkout.

use clap::{Args, Parser, Subcommand};
use std::{env, path::PathBuf, process::ExitCode};

type Error = Box<dyn std::error::Error>;

#[derive(Parser)]
#[command(version, about = "Check and distribute Rust SDKs")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Inspect or run a repository's distribution plan.
    Distribution {
        #[command(subcommand)]
        operation: Distribution,
    },
    /// Check an external Rust client from Git.
    RustConsumers {
        #[command(flatten)]
        workspace: Workspace,
        #[command(flatten)]
        options: sdk_cargo::ConsumerOptions,
    },
    /// Run declared Rust SDK acceptance on Windows x64.
    WindowsRust {
        #[command(flatten)]
        workspace: Workspace,
        #[command(flatten)]
        options: sdk_cargo::WindowsOptions,
    },
    /// Verify the original notices for selected Cargo dependencies.
    RegistryNotices {
        #[command(flatten)]
        workspace: Workspace,
        /// Workspace package name.
        #[arg(long = "package", required = true)]
        packages: Vec<String>,
        /// Rust target triple.
        #[arg(long = "target", required = true)]
        targets: Vec<String>,
    },
}

#[derive(Subcommand)]
enum Distribution {
    /// Read and print the commands as JSON.
    Plan {
        #[command(flatten)]
        workspace: Workspace,
    },
    /// Execute the current host's declared commands.
    Check {
        #[command(flatten)]
        workspace: Workspace,
        #[arg(long, value_parser = sdk_distribution::PLATFORMS)]
        platform: Option<String>,
    },
}

#[derive(Args)]
struct Workspace {
    /// Workspace directory. Defaults to the current directory.
    #[arg(long, value_name = "PATH")]
    root: Option<PathBuf>,
}

impl Workspace {
    fn selected_path(self) -> std::io::Result<PathBuf> {
        self.root.map_or_else(env::current_dir, Ok)
    }
}

fn run(command: Command) -> Result<(), Error> {
    match command {
        Command::Distribution { operation } => match operation {
            Distribution::Plan { workspace } => {
                sdk_distribution::plan(&workspace.selected_path()?)?;
            }
            Distribution::Check {
                workspace,
                platform,
            } => {
                sdk_distribution::check_native(&workspace.selected_path()?, platform.as_deref())?;
            }
        },
        Command::RustConsumers { workspace, options } => {
            let root = workspace.selected_path()?.canonicalize()?;
            sdk_cargo::run_consumer(&root, options).map_err(|error| error as Error)?;
        }
        Command::WindowsRust { workspace, options } => {
            sdk_cargo::check_windows_rust(&workspace.selected_path()?, options)
                .map_err(|error| error as Error)?;
        }
        Command::RegistryNotices {
            workspace,
            packages,
            targets,
        } => {
            sdk_cargo::verify_registry_notices(&workspace.selected_path()?, packages, targets)
                .map_err(|error| error as Error)?;
            println!("Verified registry dependency notices against the locked Cargo archives.");
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("sdk-tooling: {error}");
            ExitCode::FAILURE
        }
    }
}
