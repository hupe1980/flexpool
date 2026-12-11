//! The prices of the day-ahead and the intraday auctions, each known from its own results.

use flexpool_core::{BusinessDay, EurPerMwh};
use flexpool_rules::{Ida, IdaTimes, RuleBook};
use time::OffsetDateTime;

use crate::import::{DayPrices, ImportProblem, PriceFile};
use crate::series::Series;

/// The intraday auctions have traded quarter hours since they began, also when the day-ahead was
/// still hourly.
const QUARTER: u16 = 15;

/// Bitemporal prices per auction. An intraday auction without prices for a day was cancelled.
#[derive(Debug, Clone, Default)]
pub struct Auctions {
    /// The day-ahead.
    pub day_ahead: Series,
    /// The intraday auctions, by [`Ida::index`].
    pub intraday: [Series; 3],
}

impl Auctions {
    /// One intraday auction.
    #[must_use]
    pub const fn ida(&self, auction: Ida) -> &Series {
        match auction {
            Ida::First => &self.intraday[0],
            Ida::Second => &self.intraday[1],
            Ida::Third => &self.intraday[2],
        }
    }

    /// Adds a day's day-ahead prices, known from `published` on.
    pub fn add_day_ahead(
        &mut self,
        rows: &[(OffsetDateTime, EurPerMwh)],
        minutes: u16,
        published: OffsetDateTime,
    ) {
        add(&mut self.day_ahead, rows, minutes, published);
    }

    /// Adds a day's prices of an intraday auction per quarter hour, known from its results on.
    pub fn add_intraday(
        &mut self,
        auction: Ida,
        rows: &[(OffsetDateTime, EurPerMwh)],
        times: &IdaTimes,
    ) {
        let first = rows.partition_point(|r| r.0 < times.from);
        let series = &mut self.intraday[auction.index()];
        add(series, &rows[first..], QUARTER, times.results);
    }

    /// Adds what `files` hold of `day`: nothing for an auction without a file, without rules for the
    /// day, or that was cancelled.
    ///
    /// # Errors
    /// Every problem of a day held in part, naming the auction.
    pub fn add_intraday_files(
        &mut self,
        rules: &RuleBook,
        files: &[Option<PriceFile>; 3],
        day: &BusinessDay,
    ) -> Result<(), Vec<ImportProblem>> {
        let mut problems = Vec::new();
        for auction in Ida::ALL {
            let (Some(file), Ok(times), Ok((lo, hi, _))) = (
                &files[auction.index()],
                rules.ida(auction, day.date()),
                rules.price_limits("ida.price-limits", day.date()),
            ) else {
                continue;
            };
            match file.day(day, times.from, QUARTER, (lo, hi)) {
                Ok(rows) => {
                    let rows: DayPrices = rows.unwrap_or_default();
                    self.add_intraday(auction, &rows, &times);
                }
                Err(ps) => problems.extend(ps.into_iter().map(|p| ImportProblem {
                    message: format!("{}: {}", auction.name(), p.message),
                    ..p
                })),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

/// One version per interval in a fresh series: insertion cannot fail.
fn add(
    series: &mut Series,
    rows: &[(OffsetDateTime, EurPerMwh)],
    minutes: u16,
    known: OffsetDateTime,
) {
    for (start, price) in rows {
        let _ = series.insert(*start, minutes, *price, known);
    }
}
