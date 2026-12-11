//! An intraday auction's prices, from the latest auction of the day with results.

use flexpool_core::BusinessDay;
use flexpool_rules::{Ida, RuleBook};
use flexpool_sim::{Auctions, Series};
use rust_decimal::prelude::ToPrimitive;
use time::OffsetDateTime;

use crate::model::{Forecast, NoForecast, WINDOW_DAYS, relative};

/// The unit the intraday auctions trade, minutes.
const QUARTER: u16 = 15;

/// An intraday auction's forecast.
#[derive(Debug, Clone, PartialEq)]
pub struct AuctionForecast {
    /// The auction it starts from: the latest with results, `None` for the day-ahead.
    pub from: Option<Ida>,
    /// The deciles of every unit the auction trades.
    pub forecast: Forecast,
    /// The correlation of its errors from one unit to the next.
    pub rho: f64,
}

/// What `series` knew at `at` of the quarter hours of `[from, to)`; an hourly price is its four
/// quarters'.
fn known(
    series: &Series,
    at: OffsetDateTime,
    from: OffsetDateTime,
    to: OffsetDateTime,
) -> Vec<(OffsetDateTime, f64)> {
    series
        .at(at)
        .range(from, to)
        .into_iter()
        .filter_map(|o| Some((o.start, o.minutes, o.value.value().to_f64()?)))
        .flat_map(|(start, minutes, price)| {
            (0..minutes.div_ceil(QUARTER)).map(move |q| {
                (
                    start + time::Duration::minutes(i64::from(q * QUARTER)),
                    price,
                )
            })
        })
        .collect()
}

/// The forecast of `auction` for `day` as it stood at `at`: the prices of the latest auction that
/// traded the whole day and had results by then, spread by how far `auction` landed from that same
/// one on the past [`WINDOW_DAYS`] days. The latest auction is the best start: on fourteen months
/// of Slovak prices each auction moves on from the one before, not back to the day-ahead.
///
/// # Errors
/// [`NoForecast`] before the day-ahead prices are known, or without rules.
pub fn auction(
    auctions: &Auctions,
    rules: &RuleBook,
    auction: Ida,
    day: &BusinessDay,
    at: OffsetDateTime,
) -> Result<AuctionForecast, NoForecast> {
    let date = day.date();
    let times = rules.ida(auction, date)?;
    let whole = |series: &Series| {
        let prices = known(series, at, day.start(), day.end());
        (prices.len() == usize::from(day.len())).then_some(prices)
    };
    let (from, centre) = Ida::ALL
        .into_iter()
        .filter(|a| *a < auction)
        .rev()
        .find_map(|a| Some((Some(a), whole(auctions.ida(a))?)))
        .or_else(|| Some((None, whole(&auctions.day_ahead)?)))
        .ok_or(NoForecast::NotPublished(date))?;
    let reference = from.map_or(&auctions.day_ahead, |a| auctions.ida(a));
    let mut history = Vec::new();
    let mut past = date;
    for _ in 0..WINDOW_DAYS {
        let Some(d) = past.previous_day().and_then(|d| BusinessDay::new(d).ok()) else {
            break;
        };
        past = d.date();
        let start = known(reference, at, d.start(), d.end());
        history.push(
            known(auctions.ida(auction), at, d.start(), d.end())
                .into_iter()
                .filter_map(|(t, price)| {
                    let i = start.binary_search_by_key(&t, |x| x.0).ok()?;
                    Some((t, price - start[i].1))
                })
                .collect(),
        );
    }
    let centre: Vec<f64> = centre.into_iter().map(|x| x.1).collect();
    let (mut forecast, rho) = relative(day, auction.name(), at, QUARTER, &centre, &history);
    forecast.intervals.retain(|i| i.start >= times.from);
    Ok(AuctionForecast {
        from,
        forecast,
        rho,
    })
}
