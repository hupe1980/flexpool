//! SunSpec over Modbus TCP, read-only (SR-001).
//!
//! [`modbus_kit`] frames the requests and matches the answers; [`sunspec_kit`] discovers the model
//! chain and decodes points with their scale factors. Both are sans-I/O: this module moves their
//! bytes and builds one kind of request, [`Request::read_holding_registers`] (function code 3).
//! No path here can encode a write.
//!
//! Power comes from the inverter model (101–103, 111–113, or 701), positive when feeding in;
//! state of charge from model 802, 124 or 713.

use std::sync::Arc;
use std::time::Duration;

use flexpool_portfolio::edge::SunSpecDevice;
use flexpool_telemetry::{Flags, Quantity};
use modbus_kit::client::{Client, Received};
use modbus_kit::{MAX_ADU, Request, Response};
use sunspec_kit::{Discovery, Found, Inventory, MAX_READ, Quantity as Point};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::Instant;

use crate::{Hub, supervise};

/// How long a TCP connect may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one read may go unanswered.
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Inverter models whose `W` is the AC power fed in, in order of preference.
const INVERTERS: [u16; 7] = [103, 102, 101, 113, 112, 111, 701];
/// Models that carry the battery's state of charge.
const BATTERIES: [u16; 3] = [802, 124, 713];

/// Reads `device` until the task is dropped, reconnecting with backoff.
pub async fn run(hub: Arc<Hub>, device: SunSpecDevice, battery: bool) {
    let id = device.id.clone();
    supervise(&hub, &id, || session(&hub, &device, battery)).await;
}

async fn session(hub: &Hub, d: &SunSpecDevice, battery: bool) -> Result<(), String> {
    let addr = format!("{}:{}", d.host, d.port);
    let sock = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addr))
        .await
        .map_err(|_| {
            format!(
                "no answer from {addr} within {} s",
                CONNECT_TIMEOUT.as_secs()
            )
        })?
        .map_err(|e| format!("cannot connect to {addr}: {e}"))?;
    let mut link = Link::new(sock, d.unit, addr);
    hub.connected(&d.id);

    let inventory = discover(&mut link).await?;
    let inverter = inventory.first_of(&INVERTERS).copied();
    let storage = inventory.first_of(&BATTERIES).copied().filter(|_| battery);
    if inverter.is_none() && storage.is_none() {
        return Err(format!(
            "{} publishes no SunSpec inverter or battery model",
            link.addr
        ));
    }
    if inverter.is_none() {
        hub.error(
            &d.id,
            "the device has no SunSpec inverter model (101–103, 111–113 or 701): power unavailable",
        );
    }
    if battery && storage.is_none() {
        hub.error(&d.id, "the device has no SunSpec battery model (802, 124 or 713): state of charge unavailable");
    }

    let poll = Duration::from_secs(u64::from(d.poll_secs.max(1)));
    // One lost answer is a device quirk; two missed rounds are an outage.
    let silent = 2 * poll + ANSWER_TIMEOUT;
    let mut last = Instant::now();
    let mut next = Instant::now();
    loop {
        tokio::time::sleep_until(next).await;
        next += poll;
        if let Some(m) = inverter
            && let Some(w) = link.model(&m, hub, &d.id).await?
        {
            last = Instant::now();
            hub.value(
                &d.id,
                &d.asset,
                Quantity::Power,
                w / 1000.0,
                Flags::default(),
            );
        }
        if let Some(m) = storage
            && let Some(soc) = link.model(&m, hub, &d.id).await?
        {
            last = Instant::now();
            hub.value(&d.id, &d.asset, Quantity::Soc, soc, Flags::default());
        }
        if last.elapsed() > silent {
            return Err(format!(
                "no measurement from {} for {} s",
                link.addr,
                last.elapsed().as_secs()
            ));
        }
    }
}

/// Walks the SunSpec model chain. A refusal is part of discovery (02 at a base that is not one);
/// a lost answer ends the session.
async fn discover(link: &mut Link) -> Result<Inventory, String> {
    let mut discovery = Discovery::new();
    while let Some(read) = discovery.next_read() {
        match link
            .read(read.address, read.count)
            .await
            .map_err(Fault::text)?
        {
            Ok(words) => discovery.feed(&words),
            Err(code) => discovery.refused(code),
        }
    }
    Ok(discovery.finish())
}

/// Why a read failed.
enum Fault {
    /// No answer in time; the request was abandoned.
    Quiet(String),
    /// An answer that breaks the protocol; the stream is still in step.
    Malformed(String),
    /// The connection is gone or out of step.
    Lost(String),
}

impl Fault {
    fn text(self) -> String {
        match self {
            Self::Quiet(s) | Self::Malformed(s) | Self::Lost(s) => s,
        }
    }
}

/// One Modbus TCP connection and its client state.
struct Link {
    sock: TcpStream,
    client: Client,
    unit: u8,
    addr: String,
    buf: Vec<u8>,
}

impl Link {
    fn new(sock: TcpStream, unit: u8, addr: String) -> Self {
        Self {
            sock,
            client: Client::tcp(),
            unit,
            addr,
            buf: Vec::with_capacity(MAX_ADU),
        }
    }

    /// Reads `found` whole and returns its quantity — power (W) for an inverter model, state of
    /// charge (%) for a battery one. `None` when the device did not answer or the point is not
    /// implemented; a malformed model is reported and skipped.
    async fn model(&mut self, found: &Found, hub: &Hub, id: &str) -> Result<Option<f64>, String> {
        let mut words = Vec::with_capacity(found.registers());
        for read in found.reads(MAX_READ) {
            match self.read(read.address, read.count).await {
                Ok(Ok(w)) => words.extend(w),
                Ok(Err(code)) => {
                    hub.error(
                        id,
                        &format!("model {} refused: exception {code:02X}", found.id),
                    );
                    return Ok(None);
                }
                // A late or broken answer is a device quirk, not an outage: report it, keep the link.
                Err(Fault::Quiet(why) | Fault::Malformed(why)) => {
                    hub.error(id, &why);
                    return Ok(None);
                }
                Err(Fault::Lost(why)) => return Err(why),
            }
        }
        // The map changed under us (a firmware update): rediscover on a new session.
        let model = found.decode(words).map_err(|e| e.to_string())?;
        let point = if INVERTERS.contains(&found.id) {
            Point::AcPower
        } else {
            Point::StateOfCharge
        };
        Ok(model
            .quantity(point)
            .ok()
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite()))
    }

    /// One function-code-3 read. `Ok(Err(code))` is the device's exception.
    async fn read(&mut self, address: u16, count: u16) -> Result<Result<Vec<u16>, u8>, Fault> {
        let request = Request::read_holding_registers(address, count)
            .map_err(|e| Fault::Lost(e.to_string()))?;
        let mut out = [0_u8; MAX_ADU];
        let n = self
            .client
            .send(self.unit, &request, &mut out)
            .map_err(|e| Fault::Lost(e.to_string()))?;
        self.sock
            .write_all(&out[..n])
            .await
            .map_err(|e| Fault::Lost(format!("sending to {} failed: {e}", self.addr)))?;
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        loop {
            match self.client.receive(&self.buf) {
                Received::NeedMore => {}
                Received::Reply { reply, consumed } => {
                    let answer = match reply.result() {
                        Ok(Response::ReadHoldingRegisters(w)) => Ok(Ok(w.iter().collect())),
                        Ok(other) => Err(Fault::Malformed(format!(
                            "unexpected answer from {}: {other:?}",
                            self.addr
                        ))),
                        Err(exception) => Ok(Err(exception.code())),
                    };
                    self.buf.drain(..consumed);
                    return answer;
                }
                Received::Invalid { error, consumed } => {
                    self.buf.drain(..consumed);
                    return Err(Fault::Malformed(format!(
                        "malformed answer from {}: {error}",
                        self.addr
                    )));
                }
                Received::Discarded { consumed, .. } => {
                    self.buf.drain(..consumed);
                    continue;
                }
                Received::Broken { length } => {
                    return Err(Fault::Lost(format!(
                        "{} sent a frame of length {length}: the stream cannot be resynchronised",
                        self.addr
                    )));
                }
            }
            let mut chunk = [0_u8; MAX_ADU];
            match tokio::time::timeout_at(deadline, self.sock.read(&mut chunk)).await {
                Ok(Ok(0)) => {
                    return Err(Fault::Lost(format!("{} closed the connection", self.addr)));
                }
                Ok(Ok(n)) => self.buf.extend_from_slice(&chunk[..n]),
                Ok(Err(e)) => {
                    return Err(Fault::Lost(format!(
                        "reading from {} failed: {e}",
                        self.addr
                    )));
                }
                Err(_) => {
                    // A late answer is then discarded as stale, never taken for the next one.
                    self.client.abandon();
                    return Err(Fault::Quiet(format!(
                        "no answer from {} within {} s",
                        self.addr,
                        ANSWER_TIMEOUT.as_secs()
                    )));
                }
            }
        }
    }
}
