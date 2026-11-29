//! The `flexpoold` command line.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// flexpool planning-plane daemon.
#[derive(Debug, Parser)]
#[command(name = "flexpoold", version, about)]
struct Args {
    /// Configuration file (TOML). Defaults to $FLEXPOOL_CONFIG; without either, defaults + environment.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon (the default).
    Serve,
    /// Validate the configuration and print every setting with its source.
    CheckConfig {
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// Probe a running daemon's /healthz (used by container health checks).
    Health {
        /// The health URL.
        #[arg(long, default_value = "http://127.0.0.1:8080/healthz")]
        url: String,
    },
}

/// Entry point of the `flexpoold` binary.
pub fn main() -> ExitCode {
    let args = Args::parse();
    match args.command.unwrap_or(Command::Serve) {
        Command::Serve => crate::commands::serve(args.config),
        Command::CheckConfig { json } => crate::commands::check_config(args.config, json),
        Command::Health { url } => crate::commands::health(&url),
    }
}
