//! `flexpool` — the flexpool command line.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// flexpool — the open market-side virtual power plant.
#[derive(Debug, Parser)]
#[command(name = "flexpool", version, about, propagate_version = true)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run flexpoold in this process.
    Serve {
        /// Configuration file (TOML). Defaults to $FLEXPOOL_CONFIG.
        #[arg(long)]
        config: Option<PathBuf>,
    },
    /// Validate a configuration and print every setting with its value and source.
    CheckConfig {
        /// Configuration file (TOML). Defaults to $FLEXPOOL_CONFIG.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Machine-readable output.
        #[arg(long)]
        json: bool,
    },
    /// Probe a running daemon.
    Health {
        /// The health URL.
        #[arg(long, default_value = "http://127.0.0.1:8080/healthz")]
        url: String,
    },
    /// Check or run a scenario file.
    Scenario {
        #[command(subcommand)]
        action: ScenarioAction,
    },
    /// Check an alarm journal or make a webhook secret.
    Alarms {
        #[command(subcommand)]
        action: AlarmsAction,
    },
    /// Check, summarise or generate a portfolio directory.
    Portfolio {
        #[command(subcommand)]
        action: PortfolioAction,
    },
    /// API tokens for remote clients.
    Token {
        #[command(subcommand)]
        action: TokenAction,
    },
    /// Print version information.
    Version,
}

#[derive(Debug, Subcommand)]
enum PortfolioAction {
    /// Validate portfolio.toml and assets.csv, listing every problem with file and line.
    Check {
        /// Portfolio directory.
        dir: PathBuf,
    },
    /// Print pools with assets, MW and MWh.
    Summary {
        /// Portfolio directory.
        dir: PathBuf,
    },
    /// Write a demo portfolio with valid (fictitious) market identifiers.
    Demo {
        /// Target directory (created).
        dir: PathBuf,
        /// Number of assets.
        #[arg(long, default_value_t = 400)]
        assets: usize,
        /// Seed.
        #[arg(long, default_value_t = 2025)]
        seed: u64,
    },
}

#[derive(Debug, Subcommand)]
enum TokenAction {
    /// Generate a token: give the token to the client, put the hash in the configuration.
    New,
}

#[derive(Debug, Subcommand)]
enum AlarmsAction {
    /// Check a journal's hash chain; names the first altered, removed or reordered line.
    Verify {
        /// Journal file (JSON Lines).
        file: PathBuf,
    },
    /// Print a new Standard Webhooks secret for paging.
    Secret,
}

#[derive(Debug, Subcommand)]
enum ScenarioAction {
    /// Validate a scenario and its data, listing every problem.
    Check {
        /// Scenario file (TOML).
        file: PathBuf,
        /// Check the scenario's faults against this portfolio directory.
        #[arg(long)]
        portfolio: Option<PathBuf>,
    },
    /// Replay a scenario to its end and print a summary (deterministic).
    Run {
        /// Scenario file (TOML).
        file: PathBuf,
    },
}

fn main() -> ExitCode {
    match Args::parse().command {
        Command::Serve { config } => flexpoold::commands::serve(config),
        Command::CheckConfig { config, json } => flexpoold::commands::check_config(config, json),
        Command::Health { url } => flexpoold::commands::health(&url),
        Command::Scenario {
            action: ScenarioAction::Check { file, portfolio },
        } => flexpoold::commands::scenario_check(&file, portfolio.as_deref()),
        Command::Scenario {
            action: ScenarioAction::Run { file },
        } => flexpoold::commands::scenario_run(&file),
        Command::Alarms {
            action: AlarmsAction::Verify { file },
        } => flexpoold::commands::alarms_verify(&file),
        Command::Alarms {
            action: AlarmsAction::Secret,
        } => flexpoold::commands::alarms_secret(),
        Command::Portfolio {
            action: PortfolioAction::Check { dir },
        } => flexpoold::commands::portfolio_check(&dir, false),
        Command::Portfolio {
            action: PortfolioAction::Summary { dir },
        } => flexpoold::commands::portfolio_check(&dir, true),
        Command::Portfolio {
            action: PortfolioAction::Demo { dir, assets, seed },
        } => {
            let (toml, csv) = flexpool_portfolio::demo::generate(assets, seed);
            let written = std::fs::create_dir_all(&dir)
                .and_then(|()| std::fs::write(dir.join(flexpool_portfolio::PORTFOLIO_FILE), toml))
                .and_then(|()| std::fs::write(dir.join(flexpool_portfolio::ASSETS_FILE), csv));
            match written {
                Ok(()) => flexpoold::commands::portfolio_check(&dir, false),
                Err(e) => {
                    eprintln!("✗ cannot write {}: {e}", dir.display());
                    ExitCode::FAILURE
                }
            }
        }
        Command::Token {
            action: TokenAction::New,
        } => {
            let mut bytes = [0_u8; 32];
            if let Err(e) = getrandom::fill(&mut bytes) {
                eprintln!("✗ no randomness available: {e}");
                return ExitCode::FAILURE;
            }
            let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            println!("token (give to the client, shown once):\n  {token}\n");
            println!("configuration (only the hash is stored; separate several with commas):");
            println!(
                "  [auth]\n  token_hashes = \"{}\"",
                flexpool_service::auth::hash_hex(&token)
            );
            ExitCode::SUCCESS
        }
        Command::Version => {
            println!(
                "flexpool {} ({} {})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            ExitCode::SUCCESS
        }
    }
}
