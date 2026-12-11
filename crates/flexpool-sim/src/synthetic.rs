//! A deterministic, plausible German day-ahead day.
//!
//! Morning and evening peaks, a midday solar dip whose depth depends on a seeded "sunniness"
//! (deep enough for negative prices on sunny days), and noise. Computed in `f64`, quantised to the
//! day's price granularity through `flexpool_core::quantize`, clamped to the price limits in force.
//! The same seed gives the same day on every platform and version (own SplitMix64, no `rand`).

use flexpool_core::{BusinessDay, EurPerMwh, Granularity, quantize};
use flexpool_rules::Ida;
use time::{Duration, OffsetDateTime};

/// SplitMix64 — tiny, deterministic, good enough for synthetic data.
#[derive(Debug, Clone)]
pub struct SplitMix64(u64);

impl SplitMix64 {
    /// A generator for `seed`.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self(seed)
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A uniform value in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        // 53 random mantissa bits.
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }
}

fn bump(hour: f64, centre: f64, width: f64) -> f64 {
    let x = (hour - centre) / width;
    (-x * x).exp()
}

/// The price of each interval of `day` at `minutes` resolution, deterministic for `seed`.
///
/// Returns `(start, price)` pairs in time order.
#[must_use]
pub fn day_ahead(
    day: &BusinessDay,
    minutes: u16,
    seed: u64,
    price_step: Granularity,
    limits: (EurPerMwh, EurPerMwh),
) -> Vec<(OffsetDateTime, EurPerMwh)> {
    let mut rng = SplitMix64::new(seed ^ u64::from(day.date().to_julian_day().unsigned_abs()));
    let sunniness = rng.unit();
    let base = 70.0 + 40.0 * rng.unit();
    let step = Duration::minutes(i64::from(minutes));
    let mut out = Vec::new();
    let mut start = day.start();
    while start < day.end() {
        let local = flexpool_core::calendar::to_berlin(start);
        let hour = f64::from(local.hour()) + f64::from(local.minute()) / 60.0;
        let shape = 38.0 * bump(hour, 8.0, 1.6) + 55.0 * bump(hour, 19.0, 1.8)
            - (40.0 + 130.0 * sunniness * sunniness) * bump(hour, 13.0, 2.4)
            - 18.0 * bump(hour, 3.5, 2.0);
        let noise = (rng.unit() - 0.5) * 12.0;
        let price = quantize(base + shape + noise, price_step)
            .map(|q| EurPerMwh::new(q.value))
            .unwrap_or(EurPerMwh::ZERO)
            .clamp(limits.0, limits.1);
        out.push((start, price));
        start += step;
    }
    out
}

/// How much of an earlier intraday auction's move away from the day-ahead a later one keeps. On the
/// median day from October 2025 to December 2026 Slovakia's IDA2 kept 0.57 of IDA1's, its IDA3 0.80
/// of IDA2's.
const KEPT: f64 = 0.7;

/// An intraday auction's price of each `day_ahead` interval, deterministic for `seed`: the day-ahead
/// price, seven tenths of the move of the `earlier` auction (on the same grid), a day-level bias and
/// AR(1) noise (ρ 0.7, about 8 €/MWh), quantised and clamped like the day-ahead. Synthetic, like the
/// day it follows: a stand-in for recorded results.
#[must_use]
pub fn intraday(
    auction: Ida,
    day: &BusinessDay,
    day_ahead: &[(OffsetDateTime, EurPerMwh)],
    earlier: Option<&[(OffsetDateTime, EurPerMwh)]>,
    seed: u64,
    price_step: Granularity,
    limits: (EurPerMwh, EurPerMwh),
) -> Vec<(OffsetDateTime, EurPerMwh)> {
    use rust_decimal::prelude::ToPrimitive as _;
    let salt: u64 = match auction {
        Ida::First => 0x1DA1_1DA1_1DA1_1DA1,
        Ida::Second => 0x1DA2_1DA2_1DA2_1DA2,
        Ida::Third => 0x1DA3_1DA3_1DA3_1DA3,
    };
    let mut rng =
        SplitMix64::new(seed ^ u64::from(day.date().to_julian_day().unsigned_abs()) ^ salt);
    let bias = (rng.unit() - 0.5) * 8.0;
    let mut ar = 0.0;
    day_ahead
        .iter()
        .enumerate()
        .map(|(i, (start, da))| {
            ar = 0.7 * ar + (rng.unit() - 0.5) * 20.0;
            let da = da.value().to_f64().unwrap_or(0.0);
            let moved = earlier
                .and_then(|e| e.get(i)?.1.value().to_f64())
                .map_or(0.0, |p| KEPT * (p - da));
            let price = quantize(da + moved + bias + ar, price_step)
                .map(|q| EurPerMwh::new(q.value))
                .unwrap_or(EurPerMwh::ZERO)
                .clamp(limits.0, limits.1);
            (*start, price)
        })
        .collect()
}

/// The products a balancing clearing price exists for, in this order: FCR, aFRR⁺, aFRR⁻.
pub const CAPACITY_PRODUCTS: [&str; 3] = ["fcr", "afrr-pos", "afrr-neg"];

/// The starts of the 4-hour balancing products of `day`: local 00:00, 04:00, … 20:00 (031). On a
/// clock-change day the first product lasts 3 or 5 hours.
#[must_use]
pub fn blocks(day: &BusinessDay) -> Vec<OffsetDateTime> {
    let mut out = Vec::with_capacity(6);
    let mut start = day.start();
    while start < day.end() {
        let local = flexpool_core::calendar::to_berlin(start);
        if local.minute() == 0
            && local.hour().is_multiple_of(4)
            && out.last().is_none_or(|l| *l != start)
        {
            out.push(start);
        }
        start += Duration::minutes(15);
    }
    out
}

/// The clearing capacity prices of `day` per block — FCR, aFRR⁺, aFRR⁻ in €/MW for the block —
/// deterministic for `seed`: a day level, a daily shape (aFRR⁺ dearer in the evening, aFRR⁻ at
/// midday, when solar pushes the system long) and noise, quantised and never negative. Synthetic: a
/// stand-in for recorded regelleistung.net results.
#[must_use]
pub fn capacity(
    day: &BusinessDay,
    seed: u64,
    price_step: Granularity,
) -> Vec<(OffsetDateTime, [EurPerMwh; 3])> {
    let mut rng = SplitMix64::new(
        seed ^ u64::from(day.date().to_julian_day().unsigned_abs()) ^ 0xFC4A_FC4A_FC4A_FC4A,
    );
    let level = [
        30.0 + 25.0 * rng.unit(),
        22.0 + 26.0 * rng.unit(),
        16.0 + 24.0 * rng.unit(),
    ];
    let starts = blocks(day);
    starts
        .iter()
        .enumerate()
        .map(|(i, start)| {
            let end = starts.get(i + 1).copied().unwrap_or_else(|| day.end());
            let hours = (end - *start).as_seconds_f64() / 3600.0;
            let centre = f64::from(flexpool_core::calendar::to_berlin(*start).hour()) + 2.0;
            let shape = [
                1.0,
                1.0 + 0.5 * bump(centre, 19.0, 3.0),
                1.0 + 0.6 * bump(centre, 13.0, 3.0),
            ];
            let mut prices = [EurPerMwh::ZERO; 3];
            for (k, p) in prices.iter_mut().enumerate() {
                let v = level[k] * shape[k] * (0.75 + 0.5 * rng.unit()) * hours / 4.0;
                *p = quantize(v.max(0.0), price_step)
                    .map(|q| EurPerMwh::new(q.value))
                    .unwrap_or(EurPerMwh::ZERO);
            }
            (*start, prices)
        })
        .collect()
}
