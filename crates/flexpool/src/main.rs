//! `flexpool`, the command line.
//!
//! Offline tools for the files an operator keeps (portfolio, scenarios, the alarm journal, real
//! prices from the ENTSO-E Transparency Platform and their forecast), the secrets and tokens the configuration needs,
//! and a health probe. It holds no platform token and makes no request to the platform: `prices
//! url` prints the request, the operator sends it. It reads files through
//! `flexpool-files` and never links the daemon: `flexpoold` serves, `flexpoold check-config`
//! checks its configuration.
//!
//! Exit codes: 0 success, 1 unhealthy or no randomness, 2 a file has problems.

mod backtest;
mod forecast;
mod heat;

use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use base64::Engine as _;
use clap::{Parser, Subcommand};
use flexpool_sim::Auction;
use sha2::{Digest as _, Sha256};

/// A file has problems.
const EXIT_PROBLEMS: u8 = 2;
/// A year of prices: the longest period the platform answers in one request.
const MAX_PRICE_DAYS: i64 = 365;

/// flexpool: the open market-side virtual power plant.
#[derive(Debug, Parser)]
#[command(name = "flexpool", version, about, propagate_version = true)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Probe a running daemon's /healthz.
    Health {
        /// The health URL.
        #[arg(long, default_value = "http://127.0.0.1:8380/healthz")]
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
    /// Real day-ahead and intraday auction prices from the ENTSO-E Transparency Platform, for a scenario.
    Prices {
        #[command(subcommand)]
        action: PricesAction,
    },
    /// Forecast day-ahead prices from a price CSV, or score the built-in models on it.
    Forecast {
        #[command(subcommand)]
        action: forecast::ForecastAction,
    },
    /// What a battery would have earned on past days: the day-ahead, then each intraday auction.
    Backtest(backtest::Options),
    /// One heat site (CHP or heat pump, tank, peak boiler) planned against day-ahead prices.
    Heat {
        #[command(subcommand)]
        action: heat::HeatAction,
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
enum PricesAction {
    /// Print the Transparency Platform request for a day's prices, and how to send it.
    Url {
        /// Delivery day (YYYY-MM-DD), Berlin.
        day: String,
        /// Days of prices, the delivery day last: 61 give a scenario its full history, 365 a
        /// backtest its year.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..=MAX_PRICE_DAYS))]
        days: u16,
        /// Auction: sdac, exaa (DE-LU and AT), ida1, ida2 or ida3.
        #[arg(long, default_value_t = Auction::Sdac)]
        auction: Auction,
        /// Bidding zone EIC.
        #[arg(long, default_value = "10Y1001A1001A82H")]
        area: String,
    },
    /// Check an A44 document against each day's rules and write the scenario's strict CSV.
    Import {
        /// The A44 document as downloaded.
        file: PathBuf,
        /// Delivery day (YYYY-MM-DD), Berlin.
        #[arg(long)]
        day: String,
        /// Days of prices, the delivery day last; each must be complete. A day without an intraday
        /// auction was cancelled and is left out.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u16).range(1..=MAX_PRICE_DAYS))]
        days: u16,
        /// Auction: sdac, exaa, ida1, ida2 or ida3. Never merged.
        #[arg(long, default_value_t = Auction::Sdac)]
        auction: Auction,
        /// Write the CSV here instead of to standard output.
        #[arg(long, short)]
        out: Option<PathBuf>,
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
        Command::Health { url } => health(&url),
        Command::Scenario {
            action: ScenarioAction::Check { file, portfolio },
        } => scenario_check(&file, portfolio.as_deref()),
        Command::Scenario {
            action: ScenarioAction::Run { file },
        } => scenario_run(&file),
        Command::Alarms {
            action: AlarmsAction::Verify { file },
        } => alarms_verify(&file),
        Command::Alarms {
            action: AlarmsAction::Secret,
        } => alarms_secret(),
        Command::Portfolio {
            action: PortfolioAction::Check { dir },
        } => portfolio_check(&dir, false),
        Command::Portfolio {
            action: PortfolioAction::Summary { dir },
        } => portfolio_check(&dir, true),
        Command::Portfolio {
            action: PortfolioAction::Demo { dir, assets, seed },
        } => portfolio_demo(&dir, assets, seed),
        Command::Prices {
            action:
                PricesAction::Url {
                    day,
                    days,
                    auction,
                    area,
                },
        } => prices_url(&day, days, auction, &area),
        Command::Prices {
            action:
                PricesAction::Import {
                    file,
                    day,
                    days,
                    auction,
                    out,
                },
        } => prices_import(&file, &day, days, auction, out.as_deref()),
        Command::Forecast { action } => forecast::run(&action),
        Command::Backtest(options) => backtest::run(&options),
        Command::Heat { action } => heat::run(&action),
        Command::Token {
            action: TokenAction::New,
        } => token_new(),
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

/// `prices url`: the request for the market days, built by entsoe; the token goes in a header the
/// operator adds, never in the URL and never through flexpool.
fn prices_url(day: &str, days: u16, auction: Auction, area: &str) -> ExitCode {
    let date = match day.parse::<entsoe::jiff::civil::Date>() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("✗ {day:?} is not a day (YYYY-MM-DD): {e}");
            return ExitCode::from(EXIT_PROBLEMS);
        }
    };
    let area = match area.parse::<entsoe::Eic>() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("✗ {area:?} is not an EIC: {e}");
            return ExitCode::from(EXIT_PROBLEMS);
        }
    };
    let mut first = date;
    for _ in 1..days {
        first = first.yesterday().unwrap_or(first);
    }
    let (contract, sequence) = auction.a44();
    let query = entsoe::Query::day_ahead_prices(area, entsoe::TimeRange::market_days(first, date))
        .param("contract_MarketAgreement.type", contract)
        .sequence(sequence);
    // One file per auction, so the files of a day do not overwrite each other.
    let name = match auction {
        Auction::Sdac => day.to_owned(),
        other => format!("{day}-{other}"),
    };
    for request in query.requests() {
        println!("{}", request.url());
        println!();
        println!("# With your Transparency Platform token in a header, never in the URL:");
        println!(
            "curl -sS -H \"{}: $ENTSOE_TOKEN\" '{}' -o {name}.xml",
            entsoe::TOKEN_HEADER,
            request.url()
        );
        println!(
            "flexpool prices import {name}.xml --day {day}{}{} --out {name}.csv",
            if days == 1 {
                String::new()
            } else {
                format!(" --days {days}")
            },
            if auction == Auction::Sdac {
                String::new()
            } else {
                format!(" --auction {auction}")
            }
        );
    }
    println!();
    println!("{}", entsoe::ATTRIBUTION);
    ExitCode::SUCCESS
}

/// `prices import`: the A44 document checked against each day's dated rules (market time unit,
/// price limits), written as the strict CSV a scenario replays and `forecast` reads.
fn prices_import(
    file: &Path,
    day: &str,
    days: u16,
    auction: Auction,
    out: Option<&Path>,
) -> ExitCode {
    let fail = |ps: Vec<String>| problems(file, &ps);
    let date = match time::Date::parse(
        day,
        time::macros::format_description!("[year]-[month]-[day]"),
    ) {
        Ok(d) => d,
        Err(e) => {
            return fail(vec![format!(
                "--day {day:?} is not a day (YYYY-MM-DD): {e}"
            )]);
        }
    };
    let text = match flexpool_files::read_capped_utf8(file, flexpool_files::MAX_SCENARIO_BYTES) {
        Ok(t) => t,
        Err(e) => return fail(vec![e]),
    };
    let rules = match flexpool_rules::RuleBook::bundled() {
        Ok(r) => r,
        Err(ps) => return fail(ps.iter().map(ToString::to_string).collect()),
    };
    let checked = (|| {
        let shown = |ps: Vec<flexpool_sim::import::ImportProblem>| {
            ps.iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        let document = flexpool_sim::import::PriceFile::a44(&text, auction).map_err(shown)?;
        let mut rows = Vec::new();
        let (mut unit, mut cancelled) = (0, 0);
        let mut last = None;
        for back in (0..i64::from(days)).rev() {
            let date = date
                .checked_sub(time::Duration::days(back))
                .ok_or_else(|| vec!["the first day is out of range".to_owned()])?;
            let d = flexpool_core::BusinessDay::new(date).map_err(|e| vec![e.to_string()])?;
            let missing = |e: flexpool_rules::Missing| vec![e.to_string()];
            let (from, mtu, (lo, hi, _)) = match auction {
                Auction::Sdac | Auction::Exaa => (
                    d.start(),
                    rules.da_mtu(date).map_err(missing)?.0,
                    rules.da_price_limits(date).map_err(missing)?,
                ),
                // The intraday auctions trade quarter hours.
                Auction::Ida(a) => (
                    rules.ida(a, date).map_err(missing)?.from,
                    15,
                    rules
                        .price_limits("ida.price-limits", date)
                        .map_err(missing)?,
                ),
            };
            match document.day(&d, from, mtu, (lo, hi)).map_err(shown)? {
                Some(day) => rows.extend(day),
                None if matches!(auction, Auction::Ida(_)) => cancelled += 1,
                None => return Err(shown(document.without(&d, mtu))),
            }
            unit = mtu;
            last = Some(d);
        }
        match last {
            Some(d) if rows.is_empty() => Err(shown(document.without(&d, unit))),
            _ => Ok((rows, unit, cancelled)),
        }
    })();
    let (rows, mtu, cancelled) = match checked {
        Ok(c) => c,
        Err(ps) => return fail(ps),
    };
    let csv = flexpool_sim::import::to_csv(&rows);
    match out {
        Some(path) => {
            if let Err(e) = std::fs::write(path, &csv) {
                return fail(vec![format!("cannot write {}: {e}", path.display())]);
            }
        }
        None => print!("{csv}"),
    }
    let (min, max) = rows.iter().fold((rows[0].1, rows[0].1), |(a, b), (_, p)| {
        (a.min(*p), b.max(*p))
    });
    let span = if days == 1 {
        day.to_owned()
    } else {
        format!("{days} days to {day}")
    };
    eprintln!(
        "✓ {} prices of {span} ({auction}, {mtu} minutes), {min} … {max}{}{}",
        rows.len(),
        match cancelled {
            0 => String::new(),
            n => format!(", {n} day(s) without the auction"),
        },
        out.map_or_else(String::new, |p| format!(" → {}", p.display()))
    );
    match auction {
        Auction::Sdac | Auction::Exaa => {
            eprintln!("  In a scenario: [market] source = \"file\", file = \"<the CSV>\"");
            eprintln!("  Tomorrow's prices: flexpool forecast day <the CSV>");
        }
        Auction::Ida(a) => {
            eprintln!(
                "  In a scenario: [market] {a} = \"<the CSV>\", next to file",
                a = a.name()
            );
            eprintln!(
                "  What it was worth: flexpool backtest <day-ahead CSV> --{} <the CSV>",
                a.name()
            );
        }
    }
    ExitCode::SUCCESS
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> Result<[u8; N], ExitCode> {
    let mut bytes = [0_u8; N];
    getrandom::fill(&mut bytes).map_err(|e| {
        eprintln!("✗ no randomness available: {e}");
        ExitCode::FAILURE
    })?;
    Ok(bytes)
}

fn problems(what: &Path, problems: &[String]) -> ExitCode {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "✗ {}: {} problem(s):", what.display(), problems.len());
    for p in problems {
        let _ = writeln!(err, "  - {p}");
    }
    ExitCode::from(EXIT_PROBLEMS)
}

/// `health`: a plain HTTP/1.1 GET with a 3-second budget; healthy is `200` with `"status":"ok"`.
fn health(url: &str) -> ExitCode {
    let Some(rest) = url.strip_prefix("http://") else {
        eprintln!("✗ only http:// URLs are supported: {url}");
        return ExitCode::FAILURE;
    };
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(a, p)| (a, p));
    let budget = Duration::from_secs(3);
    let answer = (|| -> std::io::Result<String> {
        let addr = authority
            .to_socket_addrs()?
            .next()
            .ok_or(std::io::ErrorKind::NotFound)?;
        let mut stream = TcpStream::connect_timeout(&addr, budget)?;
        stream.set_read_timeout(Some(budget))?;
        stream.set_write_timeout(Some(budget))?;
        write!(
            stream,
            "GET /{path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n"
        )?;
        let mut body = Vec::new();
        stream.take(64 * 1024).read_to_end(&mut body)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    })();
    match answer {
        Ok(text) if text.starts_with("HTTP/1.1 200") && text.contains("\"status\":\"ok\"") => {
            println!("✓ {url} ok");
            ExitCode::SUCCESS
        }
        Ok(text) => {
            eprintln!("✗ {url}: {}", text.lines().next().unwrap_or_default());
            ExitCode::FAILURE
        }
        Err(_) => {
            eprintln!("✗ {url}: unreachable");
            ExitCode::FAILURE
        }
    }
}

/// `scenario check`: validates a scenario and its data, printing every problem.
fn scenario_check(path: &Path, portfolio_dir: Option<&Path>) -> ExitCode {
    let portfolio = match portfolio_dir
        .map(flexpool_files::load_portfolio)
        .transpose()
    {
        Ok(p) => p.map(|(p, _)| p),
        Err(ps) => return problems(portfolio_dir.unwrap_or(path), &ps),
    };
    let loaded = flexpool_files::load_scenario(path).and_then(|r| {
        // Faults are checked against a portfolio only when one is given.
        let ps = flexpool_files::fault_problems(r.scenario(), portfolio.as_ref());
        if ps.is_empty() { Ok(r) } else { Err(ps) }
    });
    let replay = match loaded {
        Ok(r) => r,
        Err(ps) => return problems(path, &ps),
    };
    let s = replay.scenario();
    let source = match &s.market {
        flexpool_sim::MarketSource::Synthetic { seed, .. } => format!("synthetic, seed {seed}"),
        flexpool_sim::MarketSource::File { path, auction, .. } => {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("xml"))
            {
                format!("ENTSO-E A44 {}, {auction}", path.display())
            } else {
                format!("file {}", path.display())
            }
        }
    };
    let history = match replay.history_days() {
        1 => "1 day of history".to_owned(),
        n => format!("{n} days of history"),
    };
    println!(
        "✓ {} — day {}, {source}, {history}, clock {} → {}",
        s.name,
        s.day,
        flexpool_sim::replay::berlin(s.start),
        flexpool_sim::replay::berlin(s.end)
    );
    let day = replay.business_day();
    let intraday: Vec<String> = flexpool_rules::Ida::ALL
        .into_iter()
        .filter(|a| replay.offers(*a))
        .map(|a| {
            let held = replay.auctions().ida(a).at(day.end());
            if held.range(day.start(), day.end()).is_empty() {
                format!("{} (cancelled that day)", a.label())
            } else {
                a.label().to_owned()
            }
        })
        .collect();
    if !intraday.is_empty() {
        println!("  intraday auctions: {}", intraday.join(", "));
    }
    let wanted = flexpool_sim::scenario::DEFAULT_HISTORY_DAYS;
    if replay.history_days() < wanted {
        println!(
            "  forecasts and plans learn from {wanted} days before the replayed one; with fewer, some models have no answer"
        );
    }
    if !s.faults.is_empty() {
        let note = if portfolio.is_some() {
            ", every asset in the portfolio"
        } else {
            " — add --portfolio DIR to check their assets"
        };
        println!("  {} fault(s){note}", s.faults.len());
    }
    for g in &s.tso_gaps {
        println!(
            "  the TSO's aFRR setpoint for {} is missing for {} s",
            g.group,
            g.to - g.from
        );
    }
    if let Some(d) = &s.dso {
        println!(
            "  a grid operator asks {} for {} to {} kW in ISPs {}–{} at {}",
            d.congestion_point,
            d.min_kw,
            d.max_kw,
            d.isps.0,
            d.isps.1,
            flexpool_sim::replay::berlin(d.request_at)
        );
    }
    ExitCode::SUCCESS
}

/// `scenario run`: replays a scenario to its end and prints the deterministic summary.
fn scenario_run(path: &Path) -> ExitCode {
    match flexpool_files::load_scenario(path) {
        Ok(r) => {
            print!("{}", r.run_to_end());
            ExitCode::SUCCESS
        }
        Err(ps) => problems(path, &ps),
    }
}

/// `portfolio check` and `summary`: validates a portfolio directory and prints its pools.
fn portfolio_check(dir: &Path, summary_only: bool) -> ExitCode {
    let (p, edge) = match flexpool_files::load_portfolio(dir) {
        Ok(loaded) => loaded,
        Err(ps) => return problems(dir, &ps),
    };
    let s = p.summary();
    let mw = |kw: flexpool_core::Kw| kw.to_mw().round_dp(1);
    let mwh = |kwh: flexpool_core::Kwh| kwh.to_mwh().round_dp(1);
    for pool in &s.pools {
        let kinds: Vec<String> = pool.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
        println!(
            "{:<12} {:>6} assets  {:>8} MW  {:>8} MWh  {} TU, {} RG  ({})",
            pool.id.as_str(),
            pool.assets,
            mw(pool.rated_kw),
            mwh(pool.energy_kwh),
            pool.technical_units,
            pool.reserve_groups.len(),
            kinds.join(", ")
        );
    }
    println!(
        "{:<12} {:>6} assets  {:>8} MW  {:>8} MWh  {} owners",
        "total",
        s.assets,
        mw(s.rated_kw),
        mwh(s.energy_kwh),
        s.owners
    );
    if !edge.is_empty() {
        let points: usize = edge.iec104.iter().map(|s| s.points.len()).sum();
        println!(
            "edge         {} SunSpec device(s), {} IEC 104 station(s) with {points} point(s)",
            edge.sunspec.len(),
            edge.iec104.len()
        );
    }
    if !summary_only {
        println!("✓ portfolio valid");
    }
    ExitCode::SUCCESS
}

/// `portfolio demo`: writes a generated portfolio, then checks it.
fn portfolio_demo(dir: &Path, assets: usize, seed: u64) -> ExitCode {
    let (toml, csv) = flexpool_portfolio::demo::generate(assets, seed);
    let written = std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(dir.join(flexpool_portfolio::PORTFOLIO_FILE), toml))
        .and_then(|()| std::fs::write(dir.join(flexpool_portfolio::ASSETS_FILE), csv));
    match written {
        Ok(()) => portfolio_check(dir, false),
        Err(e) => {
            eprintln!("✗ cannot write {}: {e}", dir.display());
            ExitCode::FAILURE
        }
    }
}

/// `alarms verify FILE`: checks a journal's chain; 0 with the record count, 2 naming the first broken line.
fn alarms_verify(path: &Path) -> ExitCode {
    match flexpool_files::verify_journal(path) {
        Ok(n) => {
            println!("✓ {}: {n} records, chain intact", path.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::from(EXIT_PROBLEMS)
        }
    }
}

/// `alarms secret`: a new Standard Webhooks secret (`whsec_` and 32 random bytes in base64).
fn alarms_secret() -> ExitCode {
    let bytes = match random::<32>() {
        Ok(b) => b,
        Err(code) => return code,
    };
    let secret = format!(
        "whsec_{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    println!(
        "secret (give to the webhook receiver, shown once):\n  {secret}\n\nconfiguration:\n  [alarms]\n  webhook_secret = \"{secret}\""
    );
    ExitCode::SUCCESS
}

/// `token new`: 32 random bytes as hex for the client; only their SHA-256 goes in the configuration.
fn token_new() -> ExitCode {
    let token = match random::<32>() {
        Ok(b) => hex(&b),
        Err(code) => return code,
    };
    println!("token (give to the client, shown once):\n  {token}\n");
    println!("configuration (only the hash is stored; separate several with commas):");
    println!(
        "  [auth]\n  token_hashes = \"{}\"",
        hex(&Sha256::digest(token.as_bytes()))
    );
    ExitCode::SUCCESS
}
