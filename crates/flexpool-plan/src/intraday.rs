//! An intraday auction prepared once for every pool, and what a past day's auctions were worth.
//!
//! The daemon's re-plan and the backtest are the same code: what the backtest earns is what the
//! installation would have done.

use flexpool_core::BusinessDay;
use flexpool_forecast::{Models, error_lag1};
use flexpool_rules::{Ida, IdaTimes, RuleBook};
use flexpool_sim::{Auctions, Series};
use rust_decimal::prelude::ToPrimitive;
use time::{Date, OffsetDateTime};

use crate::{
    Change, Market, Order, PlanError, Reserve, Risk, Session, Side, Storage, draw, execute,
    execute_change, plan, rebalance,
};

/// An intraday auction of a day, ready to re-plan in: its forecast as it stood when it was decided.
#[derive(Debug, Clone)]
pub struct Auction {
    /// Which one.
    pub auction: Ida,
    /// Its gate, results and first unit.
    pub times: IdaTimes,
    /// The auction its forecast starts from, `None` for the day-ahead.
    pub from: Option<Ida>,
    /// The start of every unit of the day.
    pub starts: Vec<OffsetDateTime>,
    /// Hours per unit.
    pub hours: f64,
    /// The first unit it trades.
    pub first: usize,
    /// One price per traded unit.
    pub scenarios: Vec<Vec<f64>>,
    /// Granularity and price limits of its orders.
    pub market: Market,
}

impl Auction {
    /// Prepares `auction` of `day` from what was known at [`IdaTimes::decided`].
    ///
    /// # Errors
    /// [`PlanError`] without rules or without day-ahead prices.
    pub fn prepare(
        auctions: &Auctions,
        rules: &RuleBook,
        auction: Ida,
        day: Date,
    ) -> Result<Self, PlanError> {
        let missing = |e: flexpool_rules::Missing| PlanError::Rules(e.to_string());
        let no = |e: &dyn std::fmt::Display| PlanError::Forecast(e.to_string());
        let times = rules.ida(auction, day).map_err(missing)?;
        let bd = BusinessDay::new(day).map_err(|e| no(&e))?;
        let f = flexpool_forecast::auction(auctions, rules, auction, &bd, times.decided)
            .map_err(|e| no(&e))?;
        let mut market = Market::from_rules(rules, day)?;
        let (lo, hi, _) = rules
            .price_limits("ida.price-limits", day)
            .map_err(missing)?;
        market.lo = lo.value().to_f64().unwrap_or(-9999.0);
        market.hi = hi.value().to_f64().unwrap_or(9999.0);
        // Another seed per auction than the day-ahead's: other draws, equally reproducible.
        let salt = match auction {
            Ida::First => 0x1DA1,
            Ida::Second => 0x1DA2,
            Ida::Third => 0x1DA3,
        };
        let scenarios = draw(&f.forecast, f.rho, seed(day) ^ salt, market.lo, market.hi)?;
        let starts = units(&bd, f.forecast.minutes);
        Ok(Self {
            auction,
            times,
            from: f.from,
            first: starts.partition_point(|t| *t < times.from),
            hours: f64::from(f.forecast.minutes) / 60.0,
            starts,
            scenarios,
            market,
        })
    }

    /// What it trades of the day.
    #[must_use]
    pub fn session(&self) -> Session<'_> {
        Session {
            starts: &self.starts,
            hours: self.hours,
            first: self.first,
        }
    }

    /// Its prices per traded unit as `auctions` knew them at `at`; `None` before its results, and
    /// for good when it was cancelled.
    #[must_use]
    pub fn prices(&self, auctions: &Auctions, at: OffsetDateTime) -> Option<Vec<f64>> {
        prices(auctions.ida(self.auction), &self.starts[self.first..], at)
    }

    /// Re-plans one storage whose `position` is the whole day's, as [`rebalance`].
    ///
    /// # Errors
    /// As [`rebalance`].
    pub fn rebalance(
        &self,
        storage: &Storage,
        position: &[f64],
        risk: Risk,
        min_gain: f64,
        reserve: Option<&Reserve>,
    ) -> Result<Change, PlanError> {
        rebalance(
            storage,
            position,
            &self.scenarios,
            &self.session(),
            risk,
            &self.market,
            min_gain,
            reserve,
        )
    }
}

/// The seed of a day's draws.
fn seed(day: Date) -> u64 {
    u64::try_from(day.to_julian_day()).unwrap_or(0)
}

/// The start of every unit of a day.
fn units(day: &BusinessDay, minutes: u16) -> Vec<OffsetDateTime> {
    let step = time::Duration::minutes(i64::from(minutes.max(1)));
    std::iter::successors(Some(day.start()), |t| Some(*t + step))
        .take_while(|t| *t < day.end())
        .collect()
}

/// One price per unit of `starts`, or `None` while any is unknown at `at`.
fn prices(series: &Series, starts: &[OffsetDateTime], at: OffsetDateTime) -> Option<Vec<f64>> {
    let end = *starts.last()? + time::Duration::minutes(1);
    let known: Vec<f64> = series
        .at(at)
        .range(*starts.first()?, end)
        .into_iter()
        .filter_map(|o| o.value.value().to_f64())
        .collect();
    (known.len() == starts.len()).then_some(known)
}

/// How a past day is traded.
#[derive(Debug, Clone, Copy)]
pub struct Terms<'a> {
    /// The models that forecast the day-ahead.
    pub models: Models<'a>,
    /// The one used.
    pub model: &'a str,
    /// How much the worst scenarios weigh.
    pub risk: Risk,
    /// The least expected gain for a storage to trade an intraday auction, €.
    pub min_gain: f64,
}

/// One intraday auction of a past day.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Traded {
    /// The gain the re-plan expected of the orders it sent, €.
    pub expected: f64,
    /// What the orders earned at the auction's prices, €.
    pub earned: f64,
    /// Orders sent; none where every storage kept its position.
    pub orders: usize,
}

/// A past day traded on paper, over all storages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DayTrack {
    /// The delivery day.
    pub day: Date,
    /// What the day-ahead earned, €.
    pub day_ahead: f64,
    /// Per intraday auction, by [`Ida::index`]; `None` where it was cancelled.
    pub intraday: [Option<Traded>; 3],
}

/// Trades the past `day` on paper: the day-ahead on the forecast that stood at its gate, then each
/// intraday auction from the position the one before left. Every decision reads only what was
/// published when it was due (045-intraday-auctions/SR-005).
///
/// # Errors
/// [`PlanError`] when a decision cannot be made: no price history yet, no rules.
pub fn track(
    auctions: &Auctions,
    rules: &RuleBook,
    day: Date,
    storages: &[Storage],
    terms: &Terms<'_>,
) -> Result<DayTrack, PlanError> {
    let missing = |e: flexpool_rules::Missing| PlanError::Rules(e.to_string());
    let no = |e: &dyn std::fmt::Display| PlanError::Forecast(e.to_string());
    let bd = BusinessDay::new(day).map_err(|e| no(&e))?;
    let (gate, _) = rules.gate("da.gate", day).map_err(missing)?;
    let (published, _) = rules.gate("da.publication", day).map_err(missing)?;
    let (minutes, _) = rules.da_mtu(day).map_err(missing)?;
    let view = auctions.day_ahead.at(gate);
    let forecast = terms
        .models
        .forecast(terms.model, &view, &bd, minutes)
        .map_err(|e| no(&e))?;
    let rho = error_lag1(terms.model, &view, &bd, minutes);
    let market = Market::from_rules(rules, day)?;
    let scenarios = draw(&forecast, rho, seed(day), market.lo, market.hi)?;
    let starts = units(&bd, minutes);
    let hours = f64::from(minutes) / 60.0;
    let cleared = prices(&auctions.day_ahead, &starts, published)
        .ok_or_else(|| PlanError::Forecast(format!("no day-ahead prices for {day}")))?;

    let mut out = DayTrack {
        day,
        day_ahead: 0.0,
        intraday: [None; 3],
    };
    let mut positions = Vec::with_capacity(storages.len());
    for storage in storages {
        let p = plan(
            storage, &scenarios, &starts, hours, terms.risk, &market, None,
        )?;
        let (fills, earned) = execute(&p.orders, &starts, &cleared, storage, hours);
        out.day_ahead += earned;
        let mut position = vec![0.0; starts.len()];
        apply(&mut position, &starts, &p.orders, &fills);
        // The intraday auctions trade quarter hours, also after an hourly day-ahead.
        let quarters = usize::from(minutes / 15).max(1);
        positions.push(
            position
                .into_iter()
                .flat_map(|mw| std::iter::repeat_n(mw, quarters))
                .collect::<Vec<f64>>(),
        );
    }
    for ida in Ida::ALL {
        let auction = Auction::prepare(auctions, rules, ida, day)?;
        let Some(cleared) = auction.prices(auctions, auction.times.results) else {
            continue; // cancelled
        };
        let mut traded = Traded::default();
        for (storage, position) in storages.iter().zip(&mut positions) {
            let change = auction.rebalance(storage, position, terms.risk, terms.min_gain, None)?;
            if change.kept {
                continue;
            }
            let (fills, earned) = execute_change(
                position,
                &change.orders,
                &auction.session(),
                &cleared,
                storage,
            );
            traded.expected += change.gain.expected;
            traded.earned += earned;
            traded.orders += change.orders.len();
            apply(position, &auction.starts, &change.orders, &fills);
        }
        out.intraday[ida.index()] = Some(traded);
    }
    Ok(out)
}

/// Adds what `orders` filled to a position, net MW per unit, sell positive.
pub fn apply(
    position: &mut [f64],
    starts: &[OffsetDateTime],
    orders: &[Order],
    fills: &[crate::Fill],
) {
    for (order, fill) in orders.iter().zip(fills) {
        if let Ok(i) = starts.binary_search(&order.start) {
            position[i] += match order.side {
                Side::Sell => fill.mw,
                Side::Buy => -fill.mw,
            };
        }
    }
}
