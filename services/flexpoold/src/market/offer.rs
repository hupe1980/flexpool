//! An offer for a flexibility request, built from the units behind its congestion point.
//!
//! Deterministic and checked, never solved by a model (AUT-5):
//!
//! 1. Every battery behind the congestion point becomes an [`EnergyEnvelope`] on the
//!    request's day: power from −rated (feed-in) to +rated (consumption), level between
//!    empty and full, starting half full (the state of charge at a future ISP is unknown).
//! 2. [`pool::aggregate`] sums them; [`Envelope::headroom`] says how far the pool may move
//!    from its plan in each ISP.
//! 3. In each ISP the request marks `requested`, the offer takes the deviation in the
//!    request's band, within the headroom, farthest from zero. ISPs the request leaves
//!    `available`, or where band and headroom do not meet, are not offered.
//! 4. The pool deviation is split across the batteries in proportion to their headroom and
//!    the split is proven with [`pool::check_split`]. Storage makes the aggregate an outer
//!    approximation: when a battery would run empty or full, the offer is the largest share
//!    of the wanted deviation (in 64ths, found by bisection) whose split fits. Offered powers
//!    are whole kilowatts, rounded toward zero, so an offer never promises more than fits.
//! 5. The price is the offered energy at the configured rate, rounded once to the cent.
//!
//! The pool's plan is idle until the planner hands over per-unit schedules: a battery that
//! is not scheduled has its whole range as headroom. The plan is recorded with the offer as
//! the D-Prognosis the settlement is checked against.

use flexibility::jiff::Timestamp;
use flexibility::pool::{self, Aggregate};
use flexibility::{
    Deviation, Disposition, Energy, EnergyEnvelope, Envelope, Grid, Level, Limit, Power,
    Provenance, Schedule, Series, Window,
};
use rust_decimal::{Decimal, RoundingStrategy};
use sha2::{Digest as _, Sha256};

use crate::profiles::profile::Error;

type Result<T> = std::result::Result<T, Error>;

/// What one share gives: the offered ISPs and each unit's part, if the split fits.
type Attempt = Option<(Vec<(u32, i64)>, Vec<Vec<i64>>)>;

/// The baseline every offer names: our D-Prognosis, the pool's plan.
pub const BASELINE: &str = "dprognosis@1";

/// The offer is the wanted deviation × a share of 64ths: the largest share whose split fits.
const SHARES: i64 = 64;

/// One unit that may take part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    /// The asset id, for the record.
    pub id: String,
    /// Rated power, whole watts.
    pub rated_w: i64,
    /// Usable energy, watt-seconds.
    pub energy_ws: i64,
}

/// What the offer needs besides the request and the units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    /// Our UFTP domain, the offer's sender.
    pub domain: String,
    /// EUR per MWh of offered energy.
    pub price_per_mwh: Decimal,
    /// The smallest share the grid operator may order, 0 to 1.
    pub min_activation_factor: Decimal,
}

/// An offer and what it was built from.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// The UFTP offer; `uftp`'s rules hold for it.
    pub offer: uftp::FlexOffer,
    /// The pool's planned power per ISP of the day, our D-Prognosis.
    pub prognosis: Vec<(u32, i64)>,
    /// Each unit's share of the offer, per ISP of the day.
    pub split: Vec<(String, Vec<(u32, i64)>)>,
    /// The share of the wanted deviation offered, in 64ths: 64 when all of it fits.
    pub share: i64,
}

/// Why nothing was offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Nothing {
    /// No battery sits behind the congestion point.
    NoUnits,
    /// The request marks no ISP `requested`.
    NothingRequested,
    /// The pool cannot move into any requested band.
    NoHeadroom,
    /// No split fits even after halving.
    NoSplit,
}

impl Nothing {
    /// A sentence for the desk.
    #[must_use]
    pub fn reason(&self) -> &'static str {
        match self {
            Self::NoUnits => "no battery sits behind the congestion point",
            Self::NothingRequested => "the request marks no ISP requested",
            Self::NoHeadroom => "the pool cannot move into any requested band",
            Self::NoSplit => "no split across the batteries fits, not even a small share",
        }
    }
}

fn flex(e: impl std::fmt::Display) -> Error {
    Error::new("offer", e.to_string())
}

/// A message id derived from `parts`, so the same request and portfolio give the same offer:
/// SHA-256 over the length-prefixed parts, as an RFC 9562 version 8 UUID.
#[must_use]
pub fn derived_id(parts: &[&str]) -> uftp::MessageUuid {
    let mut hash = Sha256::new();
    for p in parts {
        hash.update(format!("{}:{p};", p.len()).as_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0_u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    uftp::MessageUuid::from_bytes(bytes)
}

fn device(unit: &Unit, grid: &Grid, who: &Provenance) -> Result<EnergyEnvelope> {
    let all = Window::new(grid.start(), grid.end()).map_err(flex)?;
    let rated = Power::from_watts(unit.rated_w);
    let rated_neg = Power::from_watts(-unit.rated_w);
    let power = Envelope::unbounded(grid.clone())
        .apply(&Limit::band(all, rated_neg, rated, who.clone()).map_err(flex)?)
        .map_err(flex)?;
    let full = Energy::from_watt_seconds(unit.energy_ws);
    let half = Energy::from_watt_seconds(unit.energy_ws / 2);
    EnergyEnvelope::new(power, half)
        .level_always(
            Level::between(Energy::ZERO, full).map_err(flex)?,
            who.clone(),
        )
        .map_err(flex)
}

/// The deviation to offer in one requested ISP: in the band and the headroom, farthest from
/// zero; `None` where they do not meet or only zero fits.
fn target(min: i64, max: i64, down: Option<Deviation>, up: Option<Deviation>) -> Option<i64> {
    let lo = min.max(down.map_or(i64::MIN, Deviation::watts));
    let hi = max.min(up.map_or(i64::MAX, Deviation::watts));
    if lo > hi {
        return None;
    }
    let d = if hi.unsigned_abs() >= lo.unsigned_abs() {
        hi
    } else {
        lo
    };
    (d != 0).then_some(d)
}

/// Splits `total` across `room` in proportion; the remainder goes to the first with room.
fn split(total: i64, room: &[i64]) -> Vec<i64> {
    let sum: i128 = room.iter().map(|r| i128::from(*r)).sum();
    if sum == 0 {
        return vec![0; room.len()];
    }
    let mut parts: Vec<i64> = room
        .iter()
        .map(|r| i64::try_from(i128::from(total) * i128::from(*r) / sum).unwrap_or(0))
        .collect();
    let rest = total - parts.iter().sum::<i64>();
    if let Some(i) = room.iter().position(|r| *r != 0) {
        parts[i] += rest;
    }
    parts
}

fn spans(per_isp: &[(u32, i64)]) -> Result<Vec<uftp::PowerIsp>> {
    let mut out: Vec<uftp::PowerIsp> = Vec::new();
    for &(isp, power) in per_isp.iter().filter(|(_, p)| *p != 0) {
        if let Some(last) = out.last_mut()
            && last.power == power
            && last.span.end() + 1 == isp
        {
            last.span =
                uftp::IspSpan::new(last.span.start(), last.span.duration() + 1).map_err(flex)?;
            continue;
        }
        out.push(uftp::PowerIsp {
            span: uftp::IspSpan::single(isp).map_err(flex)?,
            power,
        });
    }
    Ok(out)
}

/// The offer for `request` from `units`, created at `now`; `Ok(Err(_))` says why there is none.
///
/// # Errors
/// A request `flexibility` cannot read, or an offer that breaks a UFTP rule.
pub fn build(
    request: &uftp::FlexRequest,
    units: &[Unit],
    terms: &Terms,
    now: Timestamp,
) -> Result<std::result::Result<Built, Nothing>> {
    if units.is_empty() {
        return Ok(Err(Nothing::NoUnits));
    }
    let bands = flexibility::uftp::request(request).map_err(flex)?;
    let grid = bands.grid().clone();
    let request_id = request.header.meta.message_id.to_string();
    let who = Provenance::new(
        terms.domain.as_str(),
        format!("offer for {request_id}"),
        now,
    );
    let devices = units
        .iter()
        .map(|u| device(u, &grid, &who))
        .collect::<Result<Vec<_>>>()?;
    let aggregate = pool::aggregate(&devices, who.clone()).map_err(flex)?;
    let idle = Schedule::new(Series::filled(grid.clone(), Power::ZERO), who.clone());
    let pool_room = aggregate.envelope().power().headroom(&idle).map_err(flex)?;
    let room: Vec<Series<flexibility::Headroom>> = devices
        .iter()
        .map(|d| d.power().headroom(&idle))
        .collect::<std::result::Result<_, _>>()
        .map_err(flex)?;

    let mut wanted: Vec<(u32, i64)> = Vec::new();
    let mut any_requested = false;
    for (isp, band) in bands.bands().iter() {
        let Some(band) = band.filter(|b| b.disposition == Disposition::Requested) else {
            continue;
        };
        any_requested = true;
        let Some(h) = pool_room.get(isp) else {
            continue;
        };
        if let Some(d) = target(band.min.watts(), band.max.watts(), h.down, h.up) {
            wanted.push((isp, d));
        }
    }
    if !any_requested {
        return Ok(Err(Nothing::NothingRequested));
    }
    if wanted.is_empty() {
        return Ok(Err(Nothing::NoHeadroom));
    }

    let exact = matches!(aggregate, Aggregate::Exact(_));
    let attempt = |share: i64| -> Result<Attempt> {
        let offered = scaled(&wanted, share);
        if offered.is_empty() {
            return Ok(None);
        }
        let per_unit = split_units(&offered, &room, &grid);
        let plans: Vec<Schedule> = per_unit
            .iter()
            .map(|v| {
                Series::new(
                    grid.clone(),
                    v.iter().map(|w| Power::from_watts(*w)).collect(),
                )
                .map(|s| Schedule::new(s, who.clone()))
            })
            .collect::<std::result::Result<_, _>>()
            .map_err(flex)?;
        let total: Vec<Power> = (0..grid.count() as usize)
            .map(|i| Power::from_watts(per_unit.iter().map(|v| v[i]).sum()))
            .collect();
        let pool_plan = Schedule::new(Series::new(grid.clone(), total).map_err(flex)?, who.clone());
        let pairs: Vec<(&EnergyEnvelope, &Schedule)> = devices.iter().zip(&plans).collect();
        let fits = pool::check_split(&pool_plan, &pairs).map_err(flex)?.fits();
        Ok(fits.then_some((offered, per_unit)))
    };
    // The whole wanted deviation, or the largest share of it whose split fits. Power bounds
    // alone are exact, so a misfit there means no share helps; levels shrink monotonically.
    let mut found = attempt(SHARES)?.map(|f| (SHARES, f));
    if found.is_none() && !exact {
        let (mut lo, mut hi) = (0, SHARES);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            match attempt(mid)? {
                Some(f) => {
                    lo = mid;
                    found = Some((mid, f));
                }
                None => hi = mid,
            }
        }
    }
    let Some((share, (offered, per_unit))) = found else {
        return Ok(Err(Nothing::NoSplit));
    };
    let offer = offer(request, &grid, &offered, terms, now)?;
    let numbers: Vec<u32> = grid.numbers().collect();
    Ok(Ok(Built {
        offer,
        prognosis: numbers.iter().map(|&n| (n, 0)).collect(),
        split: units
            .iter()
            .zip(&per_unit)
            .map(|(u, v)| {
                (
                    u.id.clone(),
                    numbers.iter().copied().zip(v.iter().copied()).collect(),
                )
            })
            .collect(),
        share,
    }))
}

/// `wanted` × `share` / [`SHARES`], toward zero to whole kilowatts; ISPs that round to zero go.
fn scaled(wanted: &[(u32, i64)], share: i64) -> Vec<(u32, i64)> {
    wanted
        .iter()
        .map(|&(isp, d)| {
            let w = i128::from(d) * i128::from(share) / i128::from(SHARES);
            (isp, i64::try_from(w / 1000 * 1000).unwrap_or(0))
        })
        .filter(|(_, d)| *d != 0)
        .collect()
}

/// Each unit's part of `offered`, per ISP of `grid`, in proportion to its headroom that way.
fn split_units(
    offered: &[(u32, i64)],
    room: &[Series<flexibility::Headroom>],
    grid: &Grid,
) -> Vec<Vec<i64>> {
    let mut per_unit = vec![vec![0_i64; grid.count() as usize]; room.len()];
    for &(isp, d) in offered {
        let i = (isp - grid.first()) as usize;
        let rooms: Vec<i64> = room
            .iter()
            .map(|r| {
                r.get(isp).map_or(0, |h| {
                    let side = if d < 0 { h.down } else { h.up };
                    side.map_or(0, |s| s.watts().abs())
                })
            })
            .collect();
        for (u, part) in split(d, &rooms).into_iter().enumerate() {
            per_unit[u][i] = part;
        }
    }
    per_unit
}

fn offer(
    request: &uftp::FlexRequest,
    grid: &Grid,
    offered: &[(u32, i64)],
    terms: &Terms,
    now: Timestamp,
) -> Result<uftp::FlexOffer> {
    let header = &request.header;
    let request_id = header.meta.message_id;
    let isps = spans(offered)?;
    let minutes = i128::from(grid.isp().minutes());
    // Watt-minutes → MWh is ÷ 60 000 000; exact in Decimal, rounded once to the cent.
    let watt_minutes: i128 = offered
        .iter()
        .map(|(_, w)| i128::from(*w).abs() * minutes)
        .sum();
    let mwh = Decimal::from_i128_with_scale(watt_minutes, 0) / Decimal::from(60_000_000_u32);
    let mut price = (mwh * terms.price_per_mwh)
        .round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    price.rescale(2);
    let first = offered.first().map_or(grid.first(), |(isp, _)| *isp);
    let starts = grid.interval(first).map_or(grid.start(), |w| w.from());
    let message_id = derived_id(&[
        "flex-offer",
        &request_id.to_string(),
        &request.revision.to_string(),
        &terms.domain,
        &format!("{offered:?}"),
    ]);
    let meta = uftp::Metadata::new(
        terms
            .domain
            .parse()
            .map_err(|e| Error::new("domain", format!("{e}")))?,
        header.meta.sender_domain.clone(),
        now,
        message_id,
    )
    .in_conversation(header.meta.conversation_id);
    let mut min_factor = terms.min_activation_factor.normalize();
    if min_factor.scale() > 2 {
        min_factor = min_factor.round_dp_with_strategy(2, RoundingStrategy::ToPositiveInfinity);
    }
    let offer = uftp::FlexOffer {
        header: uftp::FlexHeader::new(
            meta,
            header.time_zone.clone(),
            header.period,
            header.congestion_point.clone(),
        )
        .with_isp_duration(header.isp_duration),
        expiration: request.expiration.min(starts),
        unsolicited: Some(false),
        flex_request_message_id: Some(request_id),
        contract_id: request.contract_id.clone(),
        d_prognosis_message_id: None,
        baseline_reference: Some(BASELINE.into()),
        currency: uftp::Currency::EUR,
        options: vec![uftp::OfferOption {
            option_reference: "opt-1".into(),
            price: uftp::Amount::new(price).map_err(|e| Error::new("price", e.to_string()))?,
            min_activation_factor: uftp::ActivationFactor::new(min_factor)
                .map_err(|e| Error::new("min_activation_factor", e.to_string()))?,
            isps,
        }],
    };
    uftp::Message::from(offer.clone())
        .validate()
        .map_err(|r| Error::new("offer", r.to_string()))?;
    Ok(offer)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;

    #[test]
    fn the_target_is_in_band_and_headroom_and_farthest_from_zero() {
        let d = |w| Some(Deviation::from_watts(w));
        assert_eq!(target(-3_000, -1_000, d(-2_000), d(2_000)), Some(-2_000));
        assert_eq!(
            target(-3_000, -1_000, d(-500), d(2_000)),
            None,
            "band out of reach"
        );
        assert_eq!(target(0, 8_000, d(-2_000), d(5_000)), Some(5_000));
        assert_eq!(target(0, 0, d(-2_000), d(2_000)), None, "only zero fits");
    }

    #[test]
    fn a_split_is_proportional_and_sums_exactly() {
        assert_eq!(split(-1_001, &[2, 1]), vec![-668, -333]);
        assert_eq!(split(-1_001, &[2, 1]).iter().sum::<i64>(), -1_001);
        assert_eq!(split(5, &[0, 0]), vec![0, 0]);
    }

    #[test]
    fn derived_ids_are_stable_version_8_uuids() {
        let a = derived_id(&["a", "bc"]);
        assert_eq!(a, derived_id(&["a", "bc"]));
        assert_ne!(a, derived_id(&["ab", "c"]), "parts are length-prefixed");
        let text = a.to_string();
        assert_eq!(text.as_bytes()[14], b'8');
    }
}
