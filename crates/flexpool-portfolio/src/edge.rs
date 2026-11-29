//! The edge file: how real assets are reached, read-only (feature 005).
//!
//! ```toml
//! [[sunspec]]                    # a SunSpec inverter or battery over Modbus TCP
//! id = "bess-hamburg-1-inv"
//! asset = "bess-hamburg-1"
//! host = "10.20.0.11"
//! port = 502                     # default 502
//! unit = 1                       # Modbus unit id, default 1
//! poll_secs = 5                  # default 5
//!
//! [[iec104]]                     # a plant controller over IEC 60870-5-104
//! id = "pv-sued-1-rtu"
//! host = "10.30.0.5"
//! port = 2404                    # default 2404
//! common_address = 1
//! poll_secs = 60                 # general interrogation interval, default 60
//! points = [
//!   { ioa = 3001, asset = "pv-sued-1", quantity = "power", scale = 1000.0 },
//! ]
//! ```
//!
//! Every problem is reported with its line (SR-006). Addresses come only from this file.

use std::collections::{BTreeMap, BTreeSet};

use flexpool_core::AssetId;
use serde::Deserialize;
use toml::Spanned;

use crate::model::{AssetKind, Portfolio};
use crate::parse::{Lines, Problem};

/// The edge file name.
pub const EDGE_FILE: &str = "edge.toml";

/// The largest IEC 104 information object address (three octets).
pub const MAX_IOA: u32 = 16_777_215;

/// What a device reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Measure {
    /// Active power (kW after scaling), generator convention.
    Power,
    /// State of charge (% after scaling).
    Soc,
}

/// A SunSpec device over Modbus TCP.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SunSpecDevice {
    /// Connection id.
    pub id: String,
    /// The asset it measures.
    pub asset: AssetId,
    /// Host name or address.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Modbus unit id.
    pub unit: u8,
    /// Seconds between reads.
    pub poll_secs: u32,
}

/// One IEC 104 information object mapped onto an asset.
#[derive(Debug, Clone, PartialEq)]
pub struct Point {
    /// Information object address.
    pub ioa: u32,
    /// The asset.
    pub asset: AssetId,
    /// What the value is.
    pub measure: Measure,
    /// Factor from the transmitted value to kW or %.
    pub scale: f64,
}

/// An IEC 104 controlled station (plant controller, RTU).
#[derive(Debug, Clone, PartialEq)]
pub struct Iec104Station {
    /// Connection id.
    pub id: String,
    /// Host name or address.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// ASDU common address.
    pub common_address: u16,
    /// Seconds between general interrogations.
    pub poll_secs: u32,
    /// Mapped points.
    pub points: Vec<Point>,
}

/// A validated edge file.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Edge {
    /// SunSpec devices.
    pub sunspec: Vec<SunSpecDevice>,
    /// IEC 104 stations.
    pub iec104: Vec<Iec104Station>,
}

impl Edge {
    /// Whether no connection is declared.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sunspec.is_empty() && self.iec104.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawEdge {
    #[serde(default)]
    sunspec: Vec<RawSunSpec>,
    #[serde(default)]
    iec104: Vec<RawIec104>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSunSpec {
    id: Spanned<String>,
    asset: Option<String>,
    host: Option<String>,
    port: Option<i64>,
    unit: Option<i64>,
    poll_secs: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawIec104 {
    id: Spanned<String>,
    host: Option<String>,
    port: Option<i64>,
    common_address: Option<i64>,
    poll_secs: Option<i64>,
    #[serde(default)]
    points: Vec<Spanned<RawPoint>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPoint {
    ioa: Option<i64>,
    asset: Option<String>,
    quantity: Option<String>,
    #[serde(default = "one")]
    scale: f64,
}

const fn one() -> f64 {
    1.0
}

struct Check<'a> {
    problems: Vec<Problem>,
    portfolio: &'a Portfolio,
}

impl Check<'_> {
    fn at(&mut self, line: usize, message: impl Into<String>) {
        self.problems.push(Problem {
            file: EDGE_FILE,
            line,
            column: None,
            message: message.into(),
        });
    }

    /// The port, or `None` (reported) when it is out of range.
    fn port(&mut self, line: usize, raw: Option<i64>, default: u16) -> Option<u16> {
        match raw.map(u16::try_from) {
            None => Some(default),
            Some(Ok(p)) if p > 0 => Some(p),
            Some(_) => {
                self.at(
                    line,
                    format!("port {} must be 1–65535", raw.unwrap_or_default()),
                );
                None
            }
        }
    }

    fn poll(&mut self, line: usize, raw: Option<i64>, default: u32) -> u32 {
        match raw {
            None => default,
            Some(s) if (1..=3600).contains(&s) => u32::try_from(s).unwrap_or(default),
            Some(s) => {
                self.at(line, format!("poll_secs {s} must be 1–3600"));
                default
            }
        }
    }

    fn required<T>(&mut self, line: usize, what: &str, v: Option<T>) -> Option<T> {
        if v.is_none() {
            self.at(line, format!("{what} is required"));
        }
        v
    }

    fn host(&mut self, line: usize, host: &str) {
        if host.is_empty()
            || host.len() > 253
            || host.chars().any(|c| c.is_whitespace() || c == '/')
        {
            self.at(line, format!("host {host:?} is not a host name or address"));
        }
    }

    fn asset(&mut self, line: usize, raw: &str, measure: Measure) -> Option<AssetId> {
        let Ok(id) = AssetId::parse(raw.to_owned()) else {
            self.at(line, format!("{raw:?} is not an asset id"));
            return None;
        };
        match self.portfolio.asset(&id) {
            None => {
                self.at(line, format!("unknown asset {id}"));
                None
            }
            Some(a) if measure == Measure::Soc && a.kind != AssetKind::Battery => {
                self.at(
                    line,
                    format!("asset {id} is not a battery and has no state of charge"),
                );
                None
            }
            Some(_) => Some(id),
        }
    }
}

/// Parses and validates an edge file against its portfolio.
///
/// # Errors
/// Every problem, each with its line.
pub fn parse_edge(text: &str, portfolio: &Portfolio) -> Result<Edge, Vec<Problem>> {
    let lines = Lines(text);
    let mut c = Check {
        problems: Vec::new(),
        portfolio,
    };
    let raw: RawEdge = match toml::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            c.at(
                e.span().map_or(0, |s| lines.of(s.start)),
                e.message().to_owned(),
            );
            return Err(c.problems);
        }
    };
    let mut edge = Edge::default();
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    let mut addresses: BTreeMap<String, usize> = BTreeMap::new();
    let mut served: BTreeMap<(AssetId, Measure), usize> = BTreeMap::new();
    let unique = |c: &mut Check<'_>,
                  map: &mut BTreeMap<String, usize>,
                  what: &str,
                  key: String,
                  line: usize| {
        if let Some(first) = map.get(&key) {
            c.at(
                line,
                format!("duplicate {what} {key} (first at line {first})"),
            );
            false
        } else {
            map.insert(key, line);
            true
        }
    };
    let mut serve = |c: &mut Check<'_>, asset: &AssetId, m: Measure, line: usize| {
        if let Some(first) = served.get(&(asset.clone(), m)) {
            let what = if m == Measure::Power {
                "power"
            } else {
                "state of charge"
            };
            c.at(
                line,
                format!("the {what} of {asset} is already read at line {first}"),
            );
        } else {
            served.insert((asset.clone(), m), line);
        }
    };

    for d in raw.sunspec {
        let line = lines.of(d.id.span().start);
        let id = d.id.into_inner();
        unique(&mut c, &mut ids, "connection id", id.clone(), line);
        let host = c.required(line, "host", d.host).unwrap_or_default();
        c.host(line, &host);
        let port = c.port(line, d.port, 502);
        let unit = match d.unit.map(u8::try_from) {
            None => 1,
            Some(Ok(u)) => u,
            Some(Err(_)) => {
                c.at(
                    line,
                    format!("unit {} must be 0–255", d.unit.unwrap_or_default()),
                );
                1
            }
        };
        let poll_secs = c.poll(line, d.poll_secs, 5);
        // An invalid port is reported once, not again as a clash with the default.
        if let Some(port) = port {
            unique(
                &mut c,
                &mut addresses,
                "device address",
                format!("{host}:{port} unit {unit}"),
                line,
            );
        }
        let port = port.unwrap_or(502);
        let raw_asset = c.required(line, "asset", d.asset);
        if let Some(asset) = raw_asset.and_then(|a| c.asset(line, &a, Measure::Power)) {
            serve(&mut c, &asset, Measure::Power, line);
            if portfolio
                .asset(&asset)
                .is_some_and(|a| a.kind == AssetKind::Battery)
            {
                serve(&mut c, &asset, Measure::Soc, line);
            }
            edge.sunspec.push(SunSpecDevice {
                id,
                asset,
                host,
                port,
                unit,
                poll_secs,
            });
        }
    }

    for s in raw.iec104 {
        let line = lines.of(s.id.span().start);
        let id = s.id.into_inner();
        unique(&mut c, &mut ids, "connection id", id.clone(), line);
        let host = c.required(line, "host", s.host).unwrap_or_default();
        c.host(line, &host);
        let port = c.port(line, s.port, 2404);
        let poll_secs = c.poll(line, s.poll_secs, 60);
        if let Some(port) = port {
            unique(
                &mut c,
                &mut addresses,
                "station address",
                format!("{host}:{port}"),
                line,
            );
        }
        let port = port.unwrap_or(2404);
        let common_address = match c.required(line, "common_address", s.common_address) {
            None => 1,
            Some(raw) => u16::try_from(raw)
                .ok()
                .filter(|a| (1..u16::MAX).contains(a))
                .unwrap_or_else(|| {
                    c.at(line, format!("common_address {raw} must be 1–65534"));
                    1
                }),
        };
        if s.points.is_empty() {
            c.at(line, "a station needs at least one point");
        }
        let mut ioas = BTreeSet::new();
        let mut points = Vec::new();
        for p in s.points {
            let pl = lines.of(p.span().start);
            let p = p.into_inner();
            let raw_ioa = c.required(pl, "ioa", p.ioa);
            let ioa = raw_ioa
                .and_then(|i| u32::try_from(i).ok())
                .filter(|i| (1..=MAX_IOA).contains(i));
            match (raw_ioa, ioa) {
                (None, _) => {}
                (Some(raw), None) => c.at(pl, format!("ioa {raw} must be 1–{MAX_IOA}")),
                (_, Some(i)) if !ioas.insert(i) => {
                    c.at(pl, format!("duplicate ioa {i} in station {id}"))
                }
                _ => {}
            }
            let measure = match c.required(pl, "quantity", p.quantity).as_deref() {
                None => None,
                Some("power") => Some(Measure::Power),
                Some("soc") => Some(Measure::Soc),
                Some(other) => {
                    c.at(
                        pl,
                        format!("quantity {other:?} must be \"power\" or \"soc\""),
                    );
                    None
                }
            };
            if !p.scale.is_finite() || p.scale == 0.0 {
                c.at(
                    pl,
                    format!("scale {} must be a finite, non-zero number", p.scale),
                );
            }
            let raw_asset = c.required(pl, "asset", p.asset);
            let asset = measure.zip(raw_asset).and_then(|(m, a)| c.asset(pl, &a, m));
            if let (Some(ioa), Some(measure), Some(asset)) = (ioa, measure, asset) {
                serve(&mut c, &asset, measure, pl);
                points.push(Point {
                    ioa,
                    asset,
                    measure,
                    scale: p.scale,
                });
            }
        }
        edge.iec104.push(Iec104Station {
            id,
            host,
            port,
            common_address,
            poll_secs,
            points,
        });
    }

    if c.problems.is_empty() {
        Ok(edge)
    } else {
        Err(c.problems)
    }
}
