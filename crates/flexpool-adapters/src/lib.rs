//! The asset edge: read-only sessions to real devices.
//!
//! - [`sunspec`]: SunSpec inverters and batteries over Modbus TCP (modbus-kit and sunspec-kit, both
//!   sans-I/O); the only request it can build is a function code 3 read.
//! - [`iec104`]: plant controllers over IEC 60870-5-104 through the kit's listen-only session —
//!   it holds no handle that could send a request; only STARTDT, TESTFR and general interrogation go
//!   out.
//!
//! Neither module has a code path that writes a register or sends a command (SR-001). Every
//! connection reconnects (SunSpec with [`Backoff`], IEC 104 with the kit's own, jittered alike) and reports its state to the [`Hub`], which owns the
//! bounded live [`flexpool_telemetry::Store`].

mod backoff;
mod connection;
pub mod iec104;
pub mod sunspec;

use std::sync::Arc;

use flexpool_portfolio::Portfolio;
use flexpool_portfolio::edge::Edge;
use flexpool_telemetry::{Store, rated_kw, stale_limit};

pub use backoff::Backoff;
pub use connection::{ConnectionStatus, ErrorEntry, Hub, MAX_ERRORS, Protocol, State, unix_now};

/// Runs `session` forever: each run that ends (an error, or the device closing the link) marks
/// the connection down with its reason, then waits for the next [`Backoff`] delay (SR-004).
async fn supervise<F, Fut>(hub: &Hub, id: &str, mut session: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    let mut backoff = Backoff::new(id);
    loop {
        hub.connecting(id);
        let started = tokio::time::Instant::now();
        let reason = match session().await {
            Ok(()) => "the device closed the connection".to_owned(),
            Err(e) => e,
        };
        hub.down(id, &reason);
        if started.elapsed() >= backoff::HEALTHY {
            backoff.reset();
        }
        tokio::time::sleep(backoff.next_delay()).await;
    }
}

/// A store for every asset of the portfolio, with stale limits from the edge file
/// (assets no connection serves keep the default and stay offline).
#[must_use]
pub fn store_for(portfolio: &Portfolio, edge: &Edge) -> Store {
    let mut store = Store::new(
        portfolio
            .assets()
            .map(|a| (a.id.clone(), rated_kw(a), stale_limit(5))),
    );
    for d in &edge.sunspec {
        store.set_limit(&d.asset, stale_limit(d.poll_secs));
    }
    for s in &edge.iec104 {
        for p in &s.points {
            store.set_limit(&p.asset, stale_limit(s.poll_secs));
        }
    }
    store
}

/// Starts one supervised session per declared connection. Must run inside a tokio runtime.
pub fn spawn(
    edge: &Edge,
    portfolio: &Portfolio,
    hub: &Arc<Hub>,
) -> Vec<tokio::task::JoinHandle<()>> {
    let mut tasks = Vec::new();
    for d in &edge.sunspec {
        let battery = portfolio
            .asset(&d.asset)
            .is_some_and(|a| a.kind == flexpool_portfolio::AssetKind::Battery);
        hub.register(
            &d.id,
            Protocol::SunSpec,
            &format!("{}:{} unit {}", d.host, d.port, d.unit),
            vec![d.asset.clone()],
        );
        tasks.push(tokio::spawn(sunspec::run(
            Arc::clone(hub),
            d.clone(),
            battery,
        )));
    }
    for s in &edge.iec104 {
        let mut assets: Vec<_> = s.points.iter().map(|p| p.asset.clone()).collect();
        assets.sort();
        assets.dedup();
        hub.register(
            &s.id,
            Protocol::Iec104,
            &format!("{}:{} CA {}", s.host, s.port, s.common_address),
            assets,
        );
        tasks.push(tokio::spawn(iec104::run(Arc::clone(hub), s.clone())));
    }
    tasks
}
