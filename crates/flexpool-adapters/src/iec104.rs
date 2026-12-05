//! IEC 60870-5-104 controlling station, listen-only (SR-001).
//!
//! The session is `iec60870`'s listen-only [`Session`]: the adapter holds no
//! handle that could send a request, so it cannot send a command. The kit sends STARTDT, TESTFR and
//! the general interrogations configured here, and reconnects 1 s doubling to 60 s, each wait
//! shortened by a random part of up to half, so stations behind one gateway never reconnect in
//! lock-step (SR-004).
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
use iec60870::{Session, SessionEvent};

use crate::Hub;

/// Reads `station` until the task is dropped.
pub async fn run(hub: Arc<Hub>, s: Iec104Station) {
    let points: HashMap<u32, &Point> = s.points.iter().map(|p| (p.ioa, p)).collect();
    let mut events = Session::builder(format!("{}:{}", s.host, s.port))
        .interrogate(CommonAddress(s.common_address))
        .interrogation_period(Duration::from_secs(u64::from(s.poll_secs)))
        .listen();
    hub.connecting(&s.id);
    while let Some(event) = events.next().await {
        match event {
            SessionEvent::Connected { .. } => hub.connected(&s.id),
            SessionEvent::Disconnected { reason, retry_in } => {
                hub.down(
                    &s.id,
                    &format!("{reason}; next attempt in {:.1} s", retry_in.as_secs_f64()),
                );
                hub.connecting(&s.id);
            }
            SessionEvent::InterrogationFailed { error, .. } => {
                hub.error(&s.id, &format!("general interrogation failed: {error}"));
            }
            SessionEvent::Station(event) => handle(&hub, &s, &points, event),
            _ => {}
        }
    }
}

fn handle(hub: &Hub, s: &Iec104Station, points: &HashMap<u32, &Point>, event: Event) {
    // The session reports losses itself (`SessionEvent::Disconnected`); only points matter here.
    if let Event::Point(p) = event {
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
    }
}
