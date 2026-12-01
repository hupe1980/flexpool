//! SunSpec over Modbus TCP, read-only (SR-001).
//!
//! ems's `SunSpec` driver is sans-I/O: it discovers the model chain and emits a measurement per poll
//! round with scale factors applied. In listening-only mode it issues nothing but function code 3
//! (read holding registers); this module only moves its bytes. Power arrives in load convention and
//! is turned into generator convention (feed-in positive); state of charge from model 802, or 124 on a battery without an inverter model.

use std::sync::Arc;
use std::time::Duration;

use ems_drv::modbus::{Cadence, SunSpec};
use ems_drv::{Driver, DriverError, DriverEvent, LinkState};
use flexpool_portfolio::edge::SunSpecDevice;
use flexpool_telemetry::{Flags, Quantity};
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::{Hub, supervise};

/// How long a TCP connect may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a device may stay silent beyond two poll intervals before the link counts as lost —
/// one lost reply is a device quirk, two missed rounds are an outage.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Reads `device` until the task is dropped, reconnecting with backoff.
pub async fn run(hub: Arc<Hub>, device: SunSpecDevice, battery: bool) {
    let id = device.id.clone();
    supervise(&hub, &id, || session(&hub, &device, battery)).await;
}

async fn session(hub: &Hub, d: &SunSpecDevice, battery: bool) -> Result<(), String> {
    let addr = format!("{}:{}", d.host, d.port);
    let mut sock = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| {
            format!(
                "no answer from {addr} within {} s",
                CONNECT_TIMEOUT.as_secs()
            )
        })?
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
    let asset = ems_drv::AssetId::new(d.asset.as_str()).map_err(|e| e.to_string())?;
    let cadence = Cadence {
        poll: time::Duration::seconds(i64::from(d.poll_secs)),
        timeout: time::Duration::seconds(5),
    };
    let mut driver = SunSpec::new(asset, d.unit, cadence).listening_only();
    driver.on_link(LinkState::Up, OffsetDateTime::now_utc());
    hub.connected(&d.id);

    let silent = Duration::from_secs(2 * u64::from(d.poll_secs)) + ANSWER_TIMEOUT;
    let mut last = Instant::now();
    let mut told_no_soc = false;
    let mut buf = vec![0_u8; 1024];
    loop {
        while let Some(out) = driver.poll_transmit() {
            sock.write_all(&out)
                .await
                .map_err(|e| format!("sending to {addr} failed: {e}"))?;
        }
        while let Some(event) = driver.poll_event() {
            let DriverEvent::Measured(m) = event else {
                continue;
            };
            last = Instant::now();
            if let Some(w) = m.power {
                // ems reports load convention (W): producing is negative.
                hub.value(
                    &d.id,
                    &d.asset,
                    Quantity::Power,
                    -w.get() / 1000.0,
                    Flags::default(),
                );
            }
            match m.soc {
                Some(soc) if battery => {
                    hub.value(
                        &d.id,
                        &d.asset,
                        Quantity::Soc,
                        soc.percent(),
                        Flags::default(),
                    );
                }
                None if battery && !told_no_soc => {
                    hub.error(&d.id, "the device has no SunSpec battery model (802 or 124): state of charge unavailable");
                    told_no_soc = true;
                }
                _ => {}
            }
        }
        let quiet = last.elapsed();
        if quiet > silent {
            return Err(format!(
                "no measurement from {addr} for {} s",
                quiet.as_secs()
            ));
        }
        let deadline = driver.poll_deadline().map_or(silent, |t| {
            (t - OffsetDateTime::now_utc())
                .try_into()
                .unwrap_or(Duration::ZERO)
        });
        let wait = deadline.min(silent - quiet);
        match tokio::time::timeout(wait, sock.read(&mut buf)).await {
            Ok(Ok(0)) => return Ok(()),
            Ok(Ok(n)) => match driver.on_bytes(&buf[..n], OffsetDateTime::now_utc()) {
                Ok(()) => {}
                // A malformed frame is a device quirk, not an outage: remember it, keep the link.
                Err(DriverError::Malformed(why)) => {
                    hub.error(&d.id, &format!("malformed answer: {why}"))
                }
                Err(e) => return Err(e.to_string()),
            },
            Ok(Err(e)) => return Err(format!("reading from {addr} failed: {e}")),
            Err(_) => driver.on_timeout(OffsetDateTime::now_utc()),
        }
    }
}
