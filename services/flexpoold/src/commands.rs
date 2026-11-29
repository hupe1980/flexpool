//! Operations shared by the `flexpoold` and `flexpool` binaries.
//!
//! Exit codes: 0 success · 1 unhealthy · 2 configuration problems · 3 cannot bind.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use flexpool_service::config::{self, CONFIG_ENV, ConfigProblem, Resolved, ServiceConfig};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Configuration problems.
pub const EXIT_CONFIG: u8 = 2;
/// The listen address is unavailable.
pub const EXIT_BIND: u8 = 3;

/// The file named by `--config` or `FLEXPOOL_CONFIG`, if any.
#[must_use]
pub fn config_path(flag: Option<PathBuf>) -> Option<PathBuf> {
    flag.or_else(|| std::env::var_os(CONFIG_ENV).map(PathBuf::from))
}

/// Resolves the daemon configuration from the file and the process environment.
///
/// # Errors
/// Every configuration problem.
pub fn load(path: Option<PathBuf>) -> Result<Resolved, Vec<ConfigProblem>> {
    let path = config_path(path);
    let resolved = config::resolve(&crate::schema(), path.as_deref(), std::env::vars())?;
    let problems = crate::cross_check(&resolved);
    if problems.is_empty() {
        Ok(resolved)
    } else {
        Err(problems)
    }
}

fn print_problems(problems: &[ConfigProblem]) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "✗ {} configuration problem(s):", problems.len());
    for p in problems {
        let _ = writeln!(err, "  - {p}");
    }
}

/// `check-config`: prints every setting with value and source, or every problem.
pub fn check_config(path: Option<PathBuf>, json: bool) -> ExitCode {
    match load(path) {
        Ok(resolved) => {
            let mut out = std::io::stdout().lock();
            if json {
                let _ = writeln!(
                    out,
                    "{}",
                    serde_json::to_string_pretty(&resolved).unwrap_or_default()
                );
            } else {
                let width = resolved.entries().map(|e| e.key.len()).max().unwrap_or(0);
                for e in resolved.entries() {
                    let _ = writeln!(
                        out,
                        "{:width$}  {:<38}  {}",
                        e.key,
                        e.display_value(),
                        e.source
                    );
                }
                let _ = writeln!(out, "✓ configuration valid");
            }
            ExitCode::SUCCESS
        }
        Err(problems) => {
            if json {
                let _ = writeln!(
                    std::io::stdout(),
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({ "problems": problems }))
                        .unwrap_or_default()
                );
            } else {
                print_problems(&problems);
            }
            ExitCode::from(EXIT_CONFIG)
        }
    }
}

/// `serve`: runs the daemon until Ctrl-C or SIGTERM.
pub fn serve(path: Option<PathBuf>) -> ExitCode {
    let resolved = match load(path) {
        Ok(r) => r,
        Err(problems) => {
            print_problems(&problems);
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    let config = ServiceConfig::from_resolved(&resolved);
    flexpool_service::telemetry::init(&config.log_format, &config.log_level);
    let desk = resolved.text("desk.dir");
    let portfolio_dir = resolved.text("portfolio.dir");
    let portfolio = if portfolio_dir.is_empty() {
        None
    } else {
        match crate::portfolio::load(std::path::Path::new(&portfolio_dir)) {
            Ok((p, edge)) => {
                let s = p.summary();
                tracing::info!(
                    dir = portfolio_dir,
                    pools = s.pools.len(),
                    assets = s.assets,
                    sunspec = edge.sunspec.len(),
                    iec104 = edge.iec104.len(),
                    "portfolio loaded"
                );
                Some((std::sync::Arc::new(p), edge))
            }
            Err(problems) => {
                let mut err = std::io::stderr().lock();
                let _ = writeln!(
                    err,
                    "✗ portfolio {portfolio_dir}: {} problem(s):",
                    problems.len()
                );
                for p in problems {
                    let _ = writeln!(err, "  - {p}");
                }
                return ExitCode::from(EXIT_CONFIG);
            }
        }
    };
    let scenario = resolved.text("sandbox.scenario");
    let sandbox = if scenario.is_empty() {
        None
    } else {
        match crate::sandbox::load(std::path::Path::new(&scenario)).and_then(|replay| {
            // Faults must name assets of the portfolio (asset-edge FR-002).
            let problems = crate::telemetry::fault_problems(
                replay.scenario(),
                portfolio.as_ref().map(|(p, _)| &**p),
            );
            if problems.is_empty() {
                Ok(replay)
            } else {
                Err(problems)
            }
        }) {
            Ok(replay) => {
                tracing::info!(scenario, day = %replay.scenario().day, "sandbox: replaying scenario");
                if portfolio.is_none() && !replay.scenario().faults.is_empty() {
                    tracing::warn!(
                        "the scenario's faults have no effect without a portfolio (portfolio.dir)"
                    );
                }
                Some(crate::sandbox::Sandbox::new(replay))
            }
            Err(problems) => {
                let mut err = std::io::stderr().lock();
                let _ = writeln!(err, "✗ scenario {scenario}: {} problem(s):", problems.len());
                for p in problems {
                    let _ = writeln!(err, "  - {p}");
                }
                return ExitCode::from(EXIT_CONFIG);
            }
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!(error = %e, "cannot start the runtime");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        // Real devices are read only without a scenario: the sandbox never touches a plant.
        let telemetry = match (&portfolio, &sandbox) {
            (Some((p, edge)), None) if !edge.is_empty() => {
                let hub = flexpool_adapters::Hub::new(flexpool_adapters::store_for(p, edge));
                let _tasks = flexpool_adapters::spawn(edge, p, &hub);
                tracing::info!(connections = edge.sunspec.len() + edge.iec104.len(), "edge: reading devices");
                Some(crate::telemetry::Telemetry::new(
                    std::sync::Arc::clone(p),
                    crate::telemetry::Source::Live(hub),
                ))
            }
            (Some((_, edge)), Some(_)) if !edge.is_empty() => {
                tracing::warn!("edge.toml is ignored in scenario mode: the simulator stands in for every device");
                None
            }
            _ => None,
        }
        .or_else(|| {
            portfolio.as_ref().map(|(p, _)| {
                crate::telemetry::Telemetry::for_parts(std::sync::Arc::clone(p), sandbox.clone())
            })
        });
        // Paging and the alarm journal; a broken journal refuses the start (alarms/SR-002).
        let webhooks = crate::webhook_urls(&resolved);
        let pager = if webhooks.is_empty() {
            None
        } else {
            match crate::pager::Pager::new(crate::pager::PagerConfig {
                urls: webhooks,
                secret: resolved.text("alarms.webhook_secret"),
                max_priority: resolved.text("alarms.webhook_priority").parse().unwrap_or(2),
                desk_url: Some(resolved.text("alarms.desk_url")).filter(|u| !u.is_empty()),
                sandbox: sandbox.is_some(),
            }) {
                Ok(p) => Some(p),
                Err(e) => {
                    let _ = writeln!(std::io::stderr(), "✗ alarms: {e}");
                    return ExitCode::from(EXIT_CONFIG);
                }
            }
        };
        let journal = resolved.text("alarms.journal");
        let journal = (!journal.is_empty()).then(|| std::path::PathBuf::from(journal));
        if journal.is_some() && sandbox.is_some() {
            tracing::warn!("alarms.journal is ignored in scenario mode: the sandbox journal stays in memory");
        }
        let alarms = match telemetry
            .clone()
            .map(|t| crate::alarms::Alarms::open(t, journal.as_deref(), pager.clone()))
            .transpose()
        {
            Ok(a) => a,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "✗ alarms: {e}");
                return ExitCode::from(EXIT_CONFIG);
            }
        };
        if let Some(a) = &alarms {
            tokio::spawn(crate::alarms::run(std::sync::Arc::clone(a)));
        }
        if let Some(p) = pager {
            tokio::spawn(p.run());
        }
        let listener = match tokio::net::TcpListener::bind(config.listen).await {
            Ok(l) => l,
            Err(e) => {
                tracing::error!(listen = %config.listen, error = %e, "cannot listen");
                let _ = writeln!(
                    std::io::stderr(),
                    "✗ cannot listen on {}: {e}",
                    config.listen
                );
                return ExitCode::from(EXIT_BIND);
            }
        };
        tracing::info!(listen = %config.listen, version = crate::VERSION, "flexpoold ready");
        let drained = flexpool_service::http::serve(
            listener,
            crate::router(
                &config,
                crate::Parts {
                    sandbox,
                    desk_dir: (!desk.is_empty()).then(|| std::path::Path::new(&desk)),
                    portfolio: portfolio.map(|(p, _)| p),
                    telemetry,
                    alarms,
                    plan: crate::plan::Settings {
                        round_trip_percent: resolved.text("plan.round_trip_percent").parse().unwrap_or(88),
                        cycle_cost: resolved.text("plan.cycle_cost").parse().unwrap_or(0),
                        max_order_mw: resolved.text("book.max_order_mw").parse().unwrap_or(0),
                        max_day_buy_eur: resolved.text("book.max_day_buy_eur").parse().unwrap_or(0),
                    },
                },
            ),
            config.limits,
            flexpool_service::http::shutdown_signal(),
        )
        .await;
        if !drained {
            tracing::warn!("grace period elapsed with requests still in flight");
        }
        tracing::info!("flexpoold stopped");
        ExitCode::SUCCESS
    })
}

/// `health`: `GET <url>` with a plain socket (the runtime image has no curl); 0 if `ok`.
pub fn health(url: &str) -> ExitCode {
    let Some(rest) = url.strip_prefix("http://") else {
        let _ = writeln!(
            std::io::stderr(),
            "✗ only http:// URLs are supported: {url}"
        );
        return ExitCode::FAILURE;
    };
    let (authority, path) = rest.split_once('/').map_or((rest, "/"), |(a, p)| (a, p));
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::FAILURE;
    };
    let result = runtime.block_on(async {
        let mut stream = tokio::time::timeout(
            Duration::from_secs(3),
            tokio::net::TcpStream::connect(authority),
        )
        .await
        .ok()?
        .ok()?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut body = Vec::new();
        tokio::time::timeout(Duration::from_secs(3), stream.read_to_end(&mut body))
            .await
            .ok()?
            .ok()?;
        Some(String::from_utf8_lossy(&body).into_owned())
    });
    match result {
        Some(text) if text.starts_with("HTTP/1.1 200") && text.contains("\"status\":\"ok\"") => {
            let _ = writeln!(std::io::stdout(), "✓ {url} ok");
            ExitCode::SUCCESS
        }
        Some(text) => {
            let line = text.lines().next().unwrap_or_default();
            let _ = writeln!(std::io::stderr(), "✗ {url}: {line}");
            ExitCode::FAILURE
        }
        None => {
            let _ = writeln!(std::io::stderr(), "✗ {url}: unreachable");
            ExitCode::FAILURE
        }
    }
}

/// `scenario check`: validates a scenario and its data, printing every problem.
pub fn scenario_check(path: &std::path::Path, portfolio: Option<&std::path::Path>) -> ExitCode {
    let portfolio = match portfolio.map(crate::portfolio::load).transpose() {
        Ok(p) => p.map(|(p, _)| p),
        Err(problems) => {
            print_problems_for("portfolio", &problems);
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    let loaded = crate::sandbox::load(path).and_then(|r| {
        // Faults are checked against a portfolio only when one is given.
        let problems = match &portfolio {
            Some(p) => crate::telemetry::fault_problems(r.scenario(), Some(p)),
            None => Vec::new(),
        };
        if problems.is_empty() {
            Ok(r)
        } else {
            Err(problems)
        }
    });
    match loaded {
        Ok(r) => {
            let s = r.scenario();
            let source = match &s.market {
                flexpool_sim::MarketSource::Synthetic { seed, history_days } => {
                    format!("synthetic, seed {seed}, {history_days} days of history")
                }
                flexpool_sim::MarketSource::File { path } => format!("file {}", path.display()),
            };
            let _ = writeln!(
                std::io::stdout(),
                "✓ {} — day {}, {source}, clock {} → {}",
                s.name,
                s.day,
                flexpool_sim::replay::berlin(s.start),
                flexpool_sim::replay::berlin(s.end)
            );
            if !s.faults.is_empty() {
                let _ = writeln!(
                    std::io::stdout(),
                    "  {} fault(s){}",
                    s.faults.len(),
                    if portfolio.is_some() {
                        ", every asset in the portfolio"
                    } else {
                        " — add --portfolio DIR to check their assets"
                    }
                );
            }
            ExitCode::SUCCESS
        }
        Err(problems) => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "✗ {}: {} problem(s):", path.display(), problems.len());
            for p in problems {
                let _ = writeln!(err, "  - {p}");
            }
            ExitCode::from(EXIT_CONFIG)
        }
    }
}

fn print_problems_for(what: &str, problems: &[String]) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "✗ {what}: {} problem(s):", problems.len());
    for p in problems {
        let _ = writeln!(err, "  - {p}");
    }
}

/// `scenario run`: replays a scenario to its end and prints the deterministic summary.
pub fn scenario_run(path: &std::path::Path) -> ExitCode {
    match crate::sandbox::load(path) {
        Ok(r) => {
            let _ = write!(std::io::stdout(), "{}", r.run_to_end());
            ExitCode::SUCCESS
        }
        Err(_) => scenario_check(path, None),
    }
}

/// `portfolio check`: validates a portfolio directory, printing a summary or every problem.
pub fn portfolio_check(dir: &std::path::Path, summary_only: bool) -> ExitCode {
    match crate::portfolio::load(dir) {
        Ok((p, edge)) => {
            let s = p.summary();
            let mut out = std::io::stdout().lock();
            let mw = |kw: flexpool_core::Kw| kw.to_mw().round_dp(1);
            let mwh = |kwh: flexpool_core::Kwh| kwh.to_mwh().round_dp(1);
            for pool in &s.pools {
                let kinds: Vec<String> =
                    pool.kinds.iter().map(|(k, n)| format!("{n} {k}")).collect();
                let _ = writeln!(
                    out,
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
            let _ = writeln!(
                out,
                "{:<12} {:>6} assets  {:>8} MW  {:>8} MWh  {} owners",
                "total",
                s.assets,
                mw(s.rated_kw),
                mwh(s.energy_kwh),
                s.owners
            );
            if !edge.is_empty() {
                let points: usize = edge.iec104.iter().map(|s| s.points.len()).sum();
                let _ = writeln!(
                    out,
                    "edge         {} SunSpec device(s), {} IEC 104 station(s) with {points} point(s)",
                    edge.sunspec.len(),
                    edge.iec104.len()
                );
            }
            if !summary_only {
                let _ = writeln!(out, "✓ portfolio valid");
            }
            ExitCode::SUCCESS
        }
        Err(problems) => {
            let mut err = std::io::stderr().lock();
            let _ = writeln!(err, "✗ {}: {} problem(s):", dir.display(), problems.len());
            for p in problems {
                let _ = writeln!(err, "  - {p}");
            }
            ExitCode::from(EXIT_CONFIG)
        }
    }
}

/// `alarms verify FILE`: checks a journal's chain; 0 with the record count, 2 naming the first broken line.
pub fn alarms_verify(path: &std::path::Path) -> ExitCode {
    match crate::alarms::verify_file(path) {
        Ok(n) => {
            let _ = writeln!(
                std::io::stdout(),
                "✓ {}: {n} records, chain intact",
                path.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "✗ {e}");
            ExitCode::from(EXIT_CONFIG)
        }
    }
}

/// `alarms secret`: prints a new Standard Webhooks secret and where it goes.
pub fn alarms_secret() -> ExitCode {
    match crate::pager::new_secret() {
        Ok(secret) => {
            let _ = writeln!(
                std::io::stdout(),
                "secret (give to the webhook receiver, shown once):\n  {secret}\n\nconfiguration:\n  [alarms]\n  webhook_secret = \"{secret}\""
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "✗ no randomness available: {e}");
            ExitCode::FAILURE
        }
    }
}
