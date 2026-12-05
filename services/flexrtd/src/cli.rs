//! The `flexrtd` command line.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// flexpool's real-time plane (sandbox).
#[derive(Debug, Parser)]
#[command(name = "flexrtd", version, about)]
struct Args {
    /// Configuration file (TOML). Without one, defaults + environment.
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the core (the default).
    Serve,
    /// Validate the configuration and print every setting with its source.
    CheckConfig,
    /// Print a fresh Ed25519 key pair for one end of the conduit.
    Keygen,
    /// Write both ends' keys at once: `flexpoold.toml` and `flexrtd.toml` (mode 0600) in `--out`.
    Pair {
        /// The directory to write them to; existing files are kept.
        #[arg(long, default_value = ".demo")]
        out: PathBuf,
    },
    /// Probe a running core's /healthz (used by container health checks).
    Health {
        /// The health URL.
        #[arg(long, default_value = "http://127.0.0.1:8390/healthz")]
        url: String,
    },
}

/// Entry point of the `flexrtd` binary.
pub fn main() -> ExitCode {
    let args = Args::parse();
    match args.command.unwrap_or(Command::Serve) {
        Command::Serve => crate::commands::serve(args.config),
        Command::CheckConfig => crate::commands::check_config(args.config),
        Command::Keygen => crate::commands::keygen(),
        Command::Pair { out } => crate::commands::pair(&out),
        Command::Health { url } => flexpool_service::http::probe(&url),
    }
}
