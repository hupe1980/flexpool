//! The adapters against a SunSpec Modbus fake and a real IEC 104 station, both recording what the
//! adapters send.
#![expect(clippy::unwrap_used, reason = "tests")]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flexpool_adapters::{Backoff, Hub, Protocol, State, store_for};
use flexpool_core::AssetId;
use flexpool_portfolio::Portfolio;
use flexpool_portfolio::edge::{Edge, Iec104Station, Measure, Point, SunSpecDevice};
use flexpool_telemetry::{QUARTERS_MAX, Quality, RECENT_MAX};
use sunspec_kit::{Image, Model, Read};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

fn demo() -> Portfolio {
    let (toml, csv) = flexpool_portfolio::demo::generate(400, 7);
    flexpool_portfolio::parse(&toml, &csv).unwrap()
}

fn id(s: &str) -> AssetId {
    AssetId::parse(s.to_owned()).unwrap()
}

/// Polls `f` every 50 ms until it holds or `secs` pass.
async fn eventually(secs: u64, what: &str, mut f: impl FnMut() -> bool) {
    let until = tokio::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(
            tokio::time::Instant::now() < until,
            "timed out waiting for {what}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

// ── A SunSpec device: a sunspec-kit `Image` behind a Modbus TCP listener, every function code recorded ──

/// A register image that answers reads and records every function code it was sent.
struct FakeSunSpec {
    image: Image,
    codes: Vec<u8>,
}

impl FakeSunSpec {
    /// The answer to one MBAP frame: the registers for a read (03), exception 02 for a missing
    /// register, exception 01 for any other function.
    fn respond(&mut self, frame: &[u8]) -> Vec<u8> {
        let fc = frame[7];
        self.codes.push(fc);
        let word = |i: usize| u16::from_be_bytes([frame[i], frame[i + 1]]);
        let pdu = match (fc, frame.len() >= 12) {
            (3, true) => match self.image.read(Read {
                address: word(8),
                count: word(10),
            }) {
                Some(words) => {
                    let mut pdu = vec![3, u8::try_from(words.len() * 2).unwrap()];
                    pdu.extend(words.iter().flat_map(|w| w.to_be_bytes()));
                    pdu
                }
                None => vec![0x83, 2],
            },
            _ => vec![fc | 0x80, 1],
        };
        let mut out = frame[..4].to_vec();
        out.extend(u16::try_from(pdu.len() + 1).unwrap().to_be_bytes());
        out.push(frame[6]);
        out.extend(pdu);
        out
    }
}

struct FakeDevice {
    addr: SocketAddr,
    device: Arc<Mutex<FakeSunSpec>>,
    tasks: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl FakeDevice {
    async fn start(at: Option<SocketAddr>, image: Image) -> Self {
        let listener = TcpListener::bind(at.unwrap_or_else(|| "127.0.0.1:0".parse().unwrap()))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let device = Arc::new(Mutex::new(FakeSunSpec {
            image,
            codes: Vec::new(),
        }));
        let tasks: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
        let (d, t) = (Arc::clone(&device), Arc::clone(&tasks));
        let accept = tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let d = Arc::clone(&d);
                t.lock().unwrap().push(tokio::spawn(async move {
                    // MBAP header (7 bytes), then the PDU whose length the header names.
                    let mut frame = vec![0_u8; 7];
                    while s.read_exact(&mut frame[..7]).await.is_ok() {
                        let len = usize::from(u16::from_be_bytes([frame[4], frame[5]]));
                        frame.resize(6 + len.max(1), 0);
                        if s.read_exact(&mut frame[7..]).await.is_err() {
                            break;
                        }
                        let answer = d.lock().unwrap().respond(&frame);
                        if s.write_all(&answer).await.is_err() {
                            break;
                        }
                    }
                }));
            }
        });
        tasks.lock().unwrap().push(accept);
        Self {
            addr,
            device,
            tasks,
        }
    }

    /// Every function code the device was sent.
    fn codes(&self) -> Vec<u8> {
        self.device.lock().unwrap().codes.clone()
    }

    /// Closes the listener and every connection.
    fn stop(&self) {
        for t in self.tasks.lock().unwrap().drain(..) {
            t.abort();
        }
    }
}

/// Common model, inverter 103 with W = 231 × 10¹, battery 802 with SoC = 873 × 10⁻¹.
fn sunspec(battery: bool) -> Image {
    let model = |id: u16, points: &[(&str, f64)]| {
        let mut m = Model::blank(id, 0).unwrap();
        for (name, value) in points {
            m.set(name, *value).unwrap();
        }
        m.words().to_vec()
    };
    let common = model(1, &[]);
    let inverter = model(103, &[("W_SF", 1.0), ("W", 2310.0)]);
    let storage = model(802, &[("SoC_SF", -1.0), ("SoC", 87.3)]);
    let models: Vec<&[u16]> = if battery {
        vec![&common, &inverter, &storage]
    } else {
        vec![&common, &inverter]
    };
    Image::sunspec(40_000, &models)
}

fn device(id: &str, asset: &str, addr: SocketAddr) -> SunSpecDevice {
    SunSpecDevice {
        id: id.into(),
        asset: self::id(asset),
        host: addr.ip().to_string(),
        port: addr.port(),
        unit: 1,
        poll_secs: 1,
    }
}

fn hub_for(p: &Portfolio, edge: &Edge) -> Arc<Hub> {
    let hub = Hub::new(store_for(p, edge));
    let _ = flexpool_adapters::spawn(edge, p, &hub);
    hub
}

fn power(hub: &Hub, asset: &str) -> Option<(f64, Quality)> {
    hub.read(|s| s.now(&id(asset), flexpool_adapters::unix_now()))
        .and_then(|n| n.power.map(|r| (r.value, r.quality)))
}

/// asset-edge/SR-001: the SunSpec adapter only ever reads; values arrive with scale and sign.
#[tokio::test(flavor = "multi_thread")]
async fn sr_001_sunspec_reads_power_and_soc_and_never_writes() {
    let p = demo();
    let dev = FakeDevice::start(None, sunspec(true)).await;
    let edge = Edge {
        sunspec: vec![device("inv", "bess-hamburg-1", dev.addr)],
        iec104: vec![],
    };
    let hub = hub_for(&p, &edge);
    eventually(10, "a SunSpec value", || {
        power(&hub, "bess-hamburg-1").is_some()
    })
    .await;
    let now = hub
        .read(|s| s.now(&id("bess-hamburg-1"), flexpool_adapters::unix_now()))
        .unwrap();
    let (w, soc) = (now.power.unwrap(), now.soc.unwrap());
    assert!(
        (w.value - 2.31).abs() < 1e-6,
        "2,310 W producing = +2.31 kW, got {}",
        w.value
    );
    assert!((soc.value - 87.3).abs() < 1e-4, "{}", soc.value);
    assert_eq!(w.quality, Quality::Good);
    let polls = dev.codes().len();
    // Ten more poll rounds (models 103 and 802 each): at least 20 more requests, all reads.
    eventually(20, "ten more poll rounds", || {
        dev.codes().len() >= polls + 20
    })
    .await;
    let codes = dev.codes();
    assert!(
        codes.iter().all(|c| *c == 3),
        "only function code 3 (read): {codes:?}"
    );
    let c = &hub.connections()[0];
    assert_eq!((c.protocol, c.state), (Protocol::SunSpec, State::Connected));
    assert!(c.values >= 2 && c.last_message.is_some());
    dev.stop();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_battery_without_the_battery_model_reports_power_and_names_the_problem() {
    let p = demo();
    let dev = FakeDevice::start(None, sunspec(false)).await;
    let edge = Edge {
        sunspec: vec![device("inv", "bess-hamburg-1", dev.addr)],
        iec104: vec![],
    };
    let hub = hub_for(&p, &edge);
    eventually(10, "a power value", || {
        power(&hub, "bess-hamburg-1").is_some()
    })
    .await;
    eventually(5, "the missing-model error", || {
        hub.connections()[0]
            .errors
            .iter()
            .any(|e| e.message.contains("battery model (802, 124 or 713)"))
    })
    .await;
    assert!(
        hub.read(|s| s.now(&id("bess-hamburg-1"), flexpool_adapters::unix_now()))
            .unwrap()
            .soc
            .is_none()
    );
    dev.stop();
}

/// US3/AC4: an outage takes the connection down and the asset offline; values return by themselves.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_device_goes_offline_and_comes_back_without_a_restart() {
    let p = demo();
    let dev = FakeDevice::start(None, sunspec(true)).await;
    let edge = Edge {
        sunspec: vec![device("inv", "bess-hamburg-1", dev.addr)],
        iec104: vec![],
    };
    let hub = hub_for(&p, &edge);
    eventually(10, "a value", || power(&hub, "bess-hamburg-1").is_some()).await;
    dev.stop();
    eventually(10, "the connection to go down", || {
        hub.connections()[0].state == State::Down
    })
    .await;
    let now = hub
        .read(|s| s.now(&id("bess-hamburg-1"), flexpool_adapters::unix_now()))
        .unwrap();
    assert_eq!(now.quality, Quality::Offline);
    assert!(now.offline_since.is_some());
    assert!(
        !hub.connections()[0].errors.is_empty(),
        "the reason is kept"
    );
    let again = FakeDevice::start(Some(dev.addr), sunspec(true)).await;
    eventually(15, "values again", || {
        hub.connections()[0].state == State::Connected && power(&hub, "bess-hamburg-1").is_some()
    })
    .await;
    again.stop();
}

// ── IEC 104: the kit's own controlled station with a handler that records every command ──────

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<String>>>);

impl iec60870::station::CommandHandler for Recorder {
    fn execute(&mut self, r: &iec60870::station::CommandRequest) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("execute {r:?}"));
        iec60870::station::Decision::Refuse
    }
    fn select(&mut self, r: &iec60870::station::CommandRequest) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("select {r:?}"));
        iec60870::station::Decision::Refuse
    }
    fn cancel(&mut self, r: &iec60870::station::CommandRequest) {
        self.0.lock().unwrap().push(format!("cancel {r:?}"));
    }
    fn clock_sync(&mut self, t: iec60870::prelude::Cp56Time2a) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("clock sync {t:?}"));
        iec60870::station::Decision::Refuse
    }
    fn reset_process(
        &mut self,
        ca: iec60870::prelude::CommonAddress,
        q: iec60870::types::ResetProcess,
    ) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("reset {ca:?} {q:?}"));
        iec60870::station::Decision::Refuse
    }
    fn counter_interrogation(
        &mut self,
        ca: iec60870::prelude::CommonAddress,
        q: iec60870::types::CounterInterrogation,
    ) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("counter {ca:?} {q:?}"));
        iec60870::station::Decision::Refuse
    }
    fn parameter(
        &mut self,
        r: &iec60870::station::ParameterRequest,
    ) -> iec60870::station::Decision {
        self.0.lock().unwrap().push(format!("parameter {r:?}"));
        iec60870::station::Decision::Refuse
    }
}

const CA: iec60870::prelude::CommonAddress = iec60870::prelude::CommonAddress(1);

async fn station(values: &[(u32, f32)]) -> (SocketAddr, iec60870::AsyncServerHandle, Recorder) {
    use iec60870::prelude::{Database, Ioa, TimeFormat};
    let mut db = Database::new();
    for (ioa, v) in values {
        let _ = db.insert(CA, Ioa(*ioa), *v).time_format(TimeFormat::None);
    }
    let server = iec60870::AsyncServer::bind("127.0.0.1:0", db)
        .await
        .unwrap();
    let (addr, handle) = (server.local_addr(), server.handle());
    let recorder = Recorder::default();
    tokio::spawn(server.run(recorder.clone()));
    (addr, handle, recorder)
}

fn rtu(addr: SocketAddr, points: Vec<Point>) -> Iec104Station {
    Iec104Station {
        id: "rtu".into(),
        host: addr.ip().to_string(),
        port: addr.port(),
        common_address: CA.0,
        poll_secs: 2,
        points,
    }
}

fn point(ioa: u32, asset: &str, measure: Measure, scale: f64) -> Point {
    Point {
        ioa,
        asset: id(asset),
        measure,
        scale,
    }
}

/// asset-edge/SR-001 + SR-002: values are scaled and mapped, IV marks invalid, and the station
/// receives no command of any kind.
#[tokio::test(flavor = "multi_thread")]
async fn sr_001_iec104_maps_values_respects_quality_and_sends_no_command() {
    let p = demo();
    let (addr, handle, recorder) = station(&[(3001, 0.5), (3002, 41.0), (9999, 1.0)]).await;
    let edge = Edge {
        sunspec: vec![],
        iec104: vec![rtu(
            addr,
            vec![
                point(3001, "pv-sued-1", Measure::Power, 1000.0),
                point(3002, "bess-hamburg-2", Measure::Soc, 1.0),
            ],
        )],
    };
    let hub = hub_for(&p, &edge);
    eventually(10, "the interrogated value", || {
        power(&hub, "pv-sued-1").is_some()
    })
    .await;
    assert_eq!(
        power(&hub, "pv-sued-1").unwrap(),
        (500.0, Quality::Good),
        "0.5 MW × 1000 = 500 kW"
    );
    let soc = hub
        .read(|s| s.now(&id("bess-hamburg-2"), flexpool_adapters::unix_now()))
        .unwrap()
        .soc
        .unwrap();
    assert!((soc.value - 41.0).abs() < 1e-6);
    assert!(
        hub.connections()[0].undeclared >= 1,
        "IOA 9999 is counted, not mapped"
    );

    handle
        .update(CA, iec60870::prelude::Ioa(3001), 0.75_f32)
        .unwrap();
    eventually(5, "the spontaneous value", || {
        power(&hub, "pv-sued-1").is_some_and(|(v, _)| (v - 750.0).abs() < 1e-3)
    })
    .await;

    let invalid = iec60870::prelude::Value::Float(iec60870::prelude::MeasuredFloat {
        value: 0.6,
        quality: iec60870::prelude::Quality::INVALID,
    });
    handle
        .update(CA, iec60870::prelude::Ioa(3001), invalid)
        .unwrap();
    eventually(5, "the invalid value", || {
        power(&hub, "pv-sued-1").is_some_and(|(_, q)| q == Quality::Invalid)
    })
    .await;

    // Let at least one more general interrogation run, then check what the station received.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(
        recorder.0.lock().unwrap().is_empty(),
        "commands received: {:?}",
        recorder.0.lock().unwrap()
    );
    assert_eq!(hub.connections()[0].state, State::Connected);

    handle.shutdown();
    eventually(40, "the station to go down", || {
        hub.connections()[0].state == State::Down
    })
    .await;
    assert_eq!(
        hub.read(|s| s.now(&id("pv-sued-1"), flexpool_adapters::unix_now()))
            .unwrap()
            .quality,
        Quality::Offline
    );
}

/// asset-edge/SR-003: a flood of values, half to undeclared addresses, leaves every series within
/// its cap and the undeclared ones counted.
#[tokio::test(flavor = "multi_thread")]
async fn sr_003_a_flooding_station_stays_bounded() {
    let p = demo();
    let (addr, handle, _) = station(&[(3001, 0.1), (5000, 0.0)]).await;
    let edge = Edge {
        sunspec: vec![],
        iec104: vec![rtu(
            addr,
            vec![point(3001, "pv-sued-1", Measure::Power, 1000.0)],
        )],
    };
    let hub = hub_for(&p, &edge);
    eventually(10, "the first value", || power(&hub, "pv-sued-1").is_some()).await;
    for i in 0..50_000_u32 {
        #[expect(clippy::cast_precision_loss, reason = "test values")]
        let v = (i % 100) as f32 / 1000.0;
        let _ = handle.update(CA, iec60870::prelude::Ioa(3001), v);
        let _ = handle.update(CA, iec60870::prelude::Ioa(5000), v);
    }
    eventually(30, "undeclared values to be counted", || {
        hub.connections()[0].undeclared > 100
    })
    .await;
    let (recent_power, recent_soc, quarters) = hub.read(|s| s.held(&id("pv-sued-1"))).unwrap();
    assert!(recent_power <= RECENT_MAX && recent_soc == 0 && quarters <= QUARTERS_MAX);
    handle.shutdown();
}

// ── Backoff (SR-004) ──────────────────────────────────────────────────────────────────────────

/// asset-edge/SR-004: 1 s doubling to 60 s with ±20 % jitter: at most 7 attempts in the first minute.
#[test]
fn sr_004_backoff_doubles_to_a_ceiling_with_bounded_jitter() {
    for conn in ["a", "b", "inv-7", "rtu"] {
        let mut b = Backoff::new(conn);
        let mut elapsed = Duration::ZERO;
        let mut attempts = 1; // the first attempt is immediate
        let mut base = 1.0_f64;
        for _ in 0..12 {
            let d = b.next_delay().as_secs_f64();
            assert!(
                d >= 0.8 * base - 1e-9 && d <= 1.2 * base + 1e-9,
                "{conn}: {d} for base {base}"
            );
            elapsed += Duration::from_secs_f64(d);
            if elapsed <= Duration::from_secs(60) {
                attempts += 1;
            }
            base = (base * 2.0).min(60.0);
        }
        assert!(attempts <= 7, "{conn}: {attempts} attempts in 60 s");
        b.reset();
        assert!(b.next_delay() <= Duration::from_millis(1200));
    }
    let (mut x, mut y) = (Backoff::new("a"), Backoff::new("b"));
    assert_ne!(
        x.next_delay(),
        y.next_delay(),
        "connections do not reconnect in lockstep"
    );
}

/// asset-edge/SR-004: a refusing device is retried with backoff while a healthy one keeps being read.
#[tokio::test(flavor = "multi_thread")]
async fn sr_004_a_refusing_device_backs_off_and_never_delays_a_healthy_one() {
    let p = demo();
    let refused = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap()
    }; // closed again: connections are refused
    let healthy = FakeDevice::start(None, sunspec(true)).await;
    let edge = Edge {
        sunspec: vec![
            device("dead", "bess-hamburg-1", refused),
            device("live", "bess-hamburg-2", healthy.addr),
        ],
        iec104: vec![],
    };
    let hub = hub_for(&p, &edge);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let by_id: BTreeMap<String, _> = hub
        .connections()
        .into_iter()
        .map(|c| (c.id.clone(), c))
        .collect();
    let dead = &by_id["dead"];
    assert_eq!(dead.state, State::Down);
    assert!(
        (2..=3).contains(&dead.attempts),
        "attempts at 0, ~1, ~3 s: {}",
        dead.attempts
    );
    assert!(
        dead.errors
            .iter()
            .any(|e| e.message.contains("cannot connect"))
    );
    let live = &by_id["live"];
    assert_eq!(live.state, State::Connected);
    assert!(
        live.values >= 4,
        "read every second meanwhile: {}",
        live.values
    );
    healthy.stop();
}

/// SC-002: a device that accepts the connection but never answers is down within two poll
/// intervals plus the 5 s answer timeout, and its asset goes offline.
#[tokio::test(flavor = "multi_thread")]
async fn sc_002_a_silent_device_is_noticed_within_poll_plus_timeout() {
    let p = demo();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s); // keep the socket open, read nothing, answer nothing
        }
    });
    let edge = Edge {
        sunspec: vec![device("mute", "bess-hamburg-1", addr)],
        iec104: vec![],
    };
    let hub = hub_for(&p, &edge);
    eventually(5, "the connection", || {
        hub.connections()[0].state == State::Connected
    })
    .await;
    let started = tokio::time::Instant::now();
    eventually(12, "the silent device to be declared down", || {
        hub.connections()[0].state == State::Down
    })
    .await;
    assert!(
        started.elapsed() <= Duration::from_secs(2 + 5 + 2),
        "noticed after {:?}",
        started.elapsed()
    );
    let c = &hub.connections()[0];
    assert!(
        c.errors
            .iter()
            .any(|e| e.message.contains("no answer") || e.message.contains("no measurement")),
        "{:?}",
        c.errors
    );
    assert_eq!(
        hub.read(|s| s.now(&id("bess-hamburg-1"), flexpool_adapters::unix_now()))
            .unwrap()
            .quality,
        Quality::Offline
    );
    silent.abort();
}
