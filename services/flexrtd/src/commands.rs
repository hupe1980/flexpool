//! The `flexrtd` binary's operations: serve, check the configuration, make key pairs.
//!
//! Exit codes: 0 success · 2 configuration problems · 3 cannot bind or open the journal.
//!
//! Three loops run beside the two listeners (the operator's and the cluster's), none waiting on
//! another: the clock steps the node once a second once its group holds a plan; while the node
//! leads, the fetch loop asks the planning plane for today's and tomorrow's plan every ten seconds
//! and the report loop writes a signed report out every five (034-rt-failover/SR-002). The core
//! opens every connection to the planning plane (IT-Mindestanforderungen v2.7 D01).

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use flexpool_rt::SIGNATURE_HEADER;
use flexpool_service::config::{self, ConfigProblem, Resolved, ServiceConfig};

use crate::cluster::HttpTransport;
use crate::core::Core;
use crate::node::Node;

/// Configuration problems.
pub const EXIT_CONFIG: u8 = 2;
/// The listen address or the journal is unavailable.
pub const EXIT_START: u8 = 3;

/// How often the plan is fetched.
pub const FETCH_EVERY: Duration = Duration::from_secs(10);
/// How often a report is written out.
pub const REPORT_EVERY: Duration = Duration::from_secs(5);
/// The longest a request to the planning plane may take.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);

/// Resolves the configuration from the file (`--config`, else `FLEXPOOL_CONFIG`) and the process
/// environment.
///
/// # Errors
/// Every configuration problem.
pub fn load(path: Option<PathBuf>) -> Result<Resolved, Vec<ConfigProblem>> {
    let path = path.or_else(|| std::env::var_os(config::CONFIG_ENV).map(PathBuf::from));
    let resolved = config::resolve(&crate::schema(), path.as_deref(), std::env::vars())?;
    let problems = crate::cross_check(&resolved);
    if problems.is_empty() {
        Ok(resolved)
    } else {
        Err(problems)
    }
}

fn print_problems(problems: &[impl std::fmt::Display]) {
    let mut err = std::io::stderr().lock();
    let _ = writeln!(err, "✗ {} problem(s):", problems.len());
    for p in problems {
        let _ = writeln!(err, "  - {p}");
    }
}

/// `check-config`: prints every setting with value and source, or every problem.
pub fn check_config(path: Option<PathBuf>) -> ExitCode {
    match load(path) {
        Ok(resolved) => {
            let mut out = std::io::stdout().lock();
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
            ExitCode::SUCCESS
        }
        Err(problems) => {
            print_problems(&problems);
            ExitCode::from(EXIT_CONFIG)
        }
    }
}

/// `keygen`: a fresh Ed25519 pair for one end of the conduit.
pub fn keygen() -> ExitCode {
    match crate::keygen() {
        Ok((secret, public)) => {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "secret  {secret}");
            let _ = writeln!(out, "public  {public}");
            let _ = writeln!(
                out,
                "\nThe secret stays in its zone: core.signing_key (flexrtd) or rt.signing_key (flexpoold).\nThe public half goes to the other end: rt.core_public_key (flexpoold) or planning.public_key (flexrtd)."
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "✗ no randomness: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `pair`: both key pairs of the conduit, written as two configuration files, each holding only
/// its end's keys: `flexpoold.toml` the planner's secret and the core's public key, `flexrtd.toml`
/// the core's secret and the planner's public key. Pass one as `--config` (or `FLEXPOOL_CONFIG`);
/// everything else comes from the environment. Existing files are kept, so a second run cannot
/// re-key a running pair.
pub fn pair(out: &std::path::Path) -> ExitCode {
    let planner = out.join("flexpoold.toml");
    let core = out.join("flexrtd.toml");
    if planner.exists() || core.exists() {
        let _ = writeln!(
            std::io::stdout(),
            "✓ keys already in {} — delete both files to make a new pair",
            out.display()
        );
        return ExitCode::SUCCESS;
    }
    let (Ok((p_secret, p_public)), Ok((c_secret, c_public))) = (crate::keygen(), crate::keygen())
    else {
        let _ = writeln!(std::io::stderr(), "✗ no randomness");
        return ExitCode::FAILURE;
    };
    let write = |path: &std::path::Path, text: String| -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(path)?.write_all(text.as_bytes())
    };
    let result = std::fs::create_dir_all(out)
        .and_then(|()| {
            write(
                &planner,
                format!(
                    "# flexpoold's end of the conduit to flexrtd, from `flexrtd pair`. A secret: never commit it.\n[rt]\nsigning_key     = \"{p_secret}\"\ncore_public_key = \"{c_public}\"\n"
                ),
            )
        })
        .and_then(|()| {
            write(
                &core,
                format!(
                    "# flexrtd's end of the conduit to flexpoold, from `flexrtd pair`. A secret: never commit it.\n[core]\nsigning_key = \"{c_secret}\"\n\n[planning]\npublic_key = \"{p_public}\"\n"
                ),
            )
        });
    match result {
        Ok(()) => {
            let _ = writeln!(
                std::io::stdout(),
                "✓ {} and {} (mode 0600)\n  flexpoold --config {0}\n  flexrtd --config {1}",
                planner.display(),
                core.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "✗ {}: {e}", out.display());
            ExitCode::FAILURE
        }
    }
}

fn lock(node: &Node) -> MutexGuard<'_, Core> {
    node.core().lock().unwrap_or_else(PoisonError::into_inner)
}

/// One fetch of every day's plan, by the leading node only; the core decides, and what it accepts
/// is held once the group committed it.
pub async fn fetch(client: &reqwest::Client, base: &str, token: &str, core: &Node) {
    if !core.leading() {
        return;
    }
    let days = lock(core).days();
    for day in days {
        let mut req = client.get(format!("{base}/api/v1/rt/plan?day={day}"));
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        match req.send().await {
            Ok(r) if r.status() == reqwest::StatusCode::OK => {
                let signature = r
                    .headers()
                    .get(SIGNATURE_HEADER)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_owned);
                match r.bytes().await {
                    Ok(body) => {
                        let _ = lock(core).offer(&body, signature.as_deref());
                    }
                    Err(e) => lock(core).unreachable(&format!("reading the plan: {e}")),
                }
            }
            // No balancing release for the day: an answer, not a fault.
            Ok(r) if r.status() == reqwest::StatusCode::NOT_FOUND => lock(core).reached(),
            Ok(r) => lock(core).unreachable(&format!("HTTP {}", r.status().as_u16())),
            Err(e) => {
                core.settle().await;
                let why = if e.is_timeout() {
                    "timed out".to_owned()
                } else if e.is_connect() {
                    "connection refused".to_owned()
                } else {
                    e.to_string()
                };
                lock(core).unreachable(&why);
                return;
            }
        }
    }
    core.settle().await;
}

/// One report out, by the leading node only; `None` from a standby.
pub async fn report(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    core: &Node,
) -> Option<bool> {
    if !core.leading() {
        return None;
    }
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let (body, signature) = lock(core).report(ms);
    let mut req = client
        .post(format!("{base}/api/v1/rt/reports"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(SIGNATURE_HEADER, signature)
        .body(body);
    if !token.is_empty() {
        req = req.bearer_auth(token);
    }
    Some(matches!(req.send().await, Ok(r) if r.status().is_success()))
}

/// `serve`: runs the core until Ctrl-C or SIGTERM.
pub fn serve(path: Option<PathBuf>) -> ExitCode {
    let resolved = match load(path) {
        Ok(r) => r,
        Err(problems) => {
            print_problems(&problems);
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    let config = ServiceConfig::from_resolved(&resolved);
    let traces =
        flexpool_service::telemetry::init("flexrtd", &config.log_format, &config.log_level, &|k| {
            std::env::var(k).ok()
        });
    let base = std::env::current_dir().unwrap_or_default();
    let cc = match crate::core_config(&resolved, &base) {
        Ok(c) => c,
        Err(problems) => {
            print_problems(&problems);
            return ExitCode::from(EXIT_CONFIG);
        }
    };
    let Ok(cluster) = crate::cluster(&resolved) else {
        return ExitCode::from(EXIT_CONFIG);
    };
    let start = cc.start;
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    else {
        return ExitCode::FAILURE;
    };
    let url = resolved
        .text("planning.url")
        .trim_end_matches('/')
        .to_owned();
    let token = resolved.secret("planning.token").expose().clone();
    let code = runtime.block_on(async move {
        let listener = match tokio::net::TcpListener::bind(config.listen).await {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "✗ cannot listen on {}: {e}",
                    config.listen
                );
                return ExitCode::from(EXIT_START);
            }
        };
        let peers = match tokio::net::TcpListener::bind(cluster.listen).await {
            Ok(l) => l,
            Err(e) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "✗ cannot listen on {}: {e}",
                    cluster.listen
                );
                return ExitCode::from(EXIT_START);
            }
        };
        let group_key = cc.signing_key.public_key();
        let transport = match HttpTransport::new(cluster.node, cc.signing_key.clone()) {
            Ok(t) => t,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "✗ {e}");
                return ExitCode::FAILURE;
            }
        };
        let node = match Node::open(cc, cluster.clone(), transport).await {
            Ok(n) => n,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "✗ {e}");
                return ExitCode::from(EXIT_START);
            }
        };
        let Ok(client) = reqwest::Client::builder().timeout(REQUEST_TIMEOUT).build() else {
            return ExitCode::FAILURE;
        };
        // The cluster listener: signed envelopes from the peers, nothing else.
        let raft = crate::cluster::routes(Arc::clone(node.journal()), cluster.clone(), group_key);
        tokio::spawn(async move {
            if let Err(e) = axum::serve(peers, raft).await {
                tracing::error!(error = %e, "the cluster listener stopped");
            }
        });
        // The clock: the sandbox time stands at its start until the group holds a plan, then runs
        // in real time from when the first plan was journaled, the same seconds on every node.
        // Waiting keeps the scenario's events (a TSO gap at 20:10) for when there is reserve to
        // deliver, however long the planning takes.
        let clock = Arc::clone(&node);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_secs(1));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut running = false;
            loop {
                every.tick().await;
                let origin = lock(&clock).origin();
                let t = origin.map_or(start, |o| {
                    let elapsed = std::time::SystemTime::now()
                        .duration_since(o)
                        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
                    start.saturating_add(elapsed)
                });
                if origin.is_some() && !running {
                    tracing::info!("the group holds a plan: the sandbox clock runs");
                    running = true;
                }
                clock.step_to(t).await;
            }
        });
        let fetcher = Arc::clone(&node);
        let (c, u, t) = (client.clone(), url.clone(), token.clone());
        tokio::spawn(async move {
            let mut every = tokio::time::interval(FETCH_EVERY);
            loop {
                every.tick().await;
                fetch(&c, &u, &t, &fetcher).await;
            }
        });
        let reporter = Arc::clone(&node);
        tokio::spawn(async move {
            let mut every = tokio::time::interval(REPORT_EVERY);
            let mut ok = true;
            loop {
                every.tick().await;
                let Some(now) = report(&client, &url, &token, &reporter).await else {
                    continue;
                };
                if now != ok {
                    if now {
                        tracing::info!("reports reach the planning plane again");
                    } else {
                        tracing::warn!("reports do not reach the planning plane");
                    }
                    ok = now;
                }
            }
        });
        tracing::info!(
            listen = %config.listen,
            cluster = %cluster.listen,
            node = cluster.node,
            voters = cluster.voters.len(),
            version = crate::VERSION,
            "flexrtd ready (sandbox)"
        );
        let app = flexpool_service::http::harden(
            crate::http::routes(Arc::clone(&node)),
            config.limits,
            &config.docs_base_url,
            config.auth.clone(),
        );
        let drained = flexpool_service::http::serve(
            listener,
            app,
            config.limits,
            flexpool_service::http::shutdown_signal(),
        )
        .await;
        if !drained {
            tracing::warn!("grace period elapsed with requests still in flight");
        }
        node.shutdown().await;
        tracing::info!("flexrtd stopped");
        ExitCode::SUCCESS
    });
    drop(runtime);
    traces.shutdown();
    code
}
