//! IEC 60870-5-104 controlling station, read-only (SR-001).
//!
//! The session sends STARTDT and general interrogations — nothing else; it has no command path.
//! 104 reports by exception, so a constant value is not resent: the interrogation is repeated every
//! `poll_secs`, which keeps correct values fresh and lets a silent station age into stale. Time tags
//! (CP56Time2a) carry no zone and are ignored; the reception time is the source time.
//! Values for addresses the edge file does not declare are counted and dropped (SR-003).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use flexpool_portfolio::edge::{Iec104Station, Measure, Point};
use flexpool_telemetry::{Flags, Quantity};
use iec60870::prelude::{CommonAddress, Event, Value};
use tokio::time::Instant;

use crate::{Hub, supervise};

/// How long the TCP connect and STARTDT may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Reads `station` until the task is dropped, reconnecting with backoff.
pub async fn run(hub: Arc<Hub>, station: Iec104Station) {
    let id = station.id.clone();
    supervise(&hub, &id, || session(&hub, &station)).await;
}

async fn session(hub: &Hub, s: &Iec104Station) -> Result<(), String> {
    let addr = format!("{}:{}", s.host, s.port);
    let peer = tokio::net::lookup_host(&addr)
        .await
        .map_err(|e| format!("cannot resolve {addr}: {e}"))?
        .next()
        .ok_or_else(|| format!("{addr} resolves to no address"))?;
    let mut client = tokio::time::timeout(CONNECT_TIMEOUT, async {
        let mut c = iec60870::AsyncClient::connect(peer).await?;
        c.start().await?;
        Ok::<_, iec60870::Error>(c)
    })
    .await
    .map_err(|_| {
        format!(
            "no answer from {addr} within {} s",
            CONNECT_TIMEOUT.as_secs()
        )
    })?
    .map_err(|e| format!("cannot start a session with {addr}: {e}"))?;
    hub.connected(&s.id);

    let ca = CommonAddress(s.common_address);
    let points: HashMap<u32, &Point> = s.points.iter().map(|p| (p.ioa, p)).collect();
    let every = Duration::from_secs(u64::from(s.poll_secs));
    loop {
        let mut replies = client
            .interrogate(ca)
            .map_err(|e| format!("general interrogation failed: {e}"))?;
        while let Some(event) = replies.next().await {
            handle(hub, s, &points, event.map_err(|e| e.to_string())?)?;
        }
        let next = Instant::now() + every;
        loop {
            let wait = next.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                break;
            }
            if let Some(event) = client.poll_event(wait).await.map_err(|e| e.to_string())? {
                handle(hub, s, &points, event)?;
            }
        }
    }
}

fn handle(
    hub: &Hub,
    s: &Iec104Station,
    points: &HashMap<u32, &Point>,
    event: Event,
) -> Result<(), String> {
    match event {
        Event::Point(p) => {
            let mapped = (p.common_address.0 == s.common_address)
                .then(|| points.get(&p.ioa.0))
                .flatten();
            let value = match p.value {
                Value::Float(m) => Some((f64::from(m.value), m.quality)),
                Value::Scaled(m) => Some((f64::from(m.value), m.quality)),
                Value::Normalized(m) => Some((f64::from(m.value.to_f32()), m.quality)),
                _ => None,
            };
            match (mapped, value) {
                (Some(point), Some((v, q))) => {
                    let flags = Flags {
                        invalid: q.is_invalid(),
                        questionable: q.is_not_topical()
                            || q.is_substituted()
                            || q.is_blocked()
                            || q.is_overflow(),
                    };
                    let quantity = match point.measure {
                        Measure::Power => Quantity::Power,
                        Measure::Soc => Quantity::Soc,
                    };
                    hub.value(&s.id, &point.asset, quantity, v * point.scale, flags);
                }
                _ => hub.undeclared(&s.id),
            }
            Ok(())
        }
        Event::Disconnected(why) => Err(format!("the station closed the link: {why}")),
        _ => Ok(()),
    }
}
