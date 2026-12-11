//! Strict import of auction prices: the day-ahead and the intraday auctions (market-replay/SR-002).
//!
//! Two formats. **CSV**: a header `start_utc,price_eur_mwh`, then one row per market time unit, the
//! start as RFC 3339 UTC and the price with a decimal point. **ENTSO-E A44**: the Transparency
//! Platform's price document (12.1.D) as downloaded, read by `entsoe`'s bounded reader; one
//! [`Auction`] is taken by its contract type and classification sequence, and the series at each
//! day's market time unit. Series are never merged: two of them for the same interval are a
//! duplicate.
//!
//! A file may hold several days. They are taken one at a time ([`PriceFile::day`]), each under the
//! market time unit and price limits that apply to it: gaps, duplicates, misaligned starts,
//! non-numeric values and prices outside the limits in force are refused. Nothing is interpolated.

use std::collections::BTreeSet;
use std::fmt;

use flexpool_core::{BusinessDay, EurPerMwh};
use flexpool_rules::Ida;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

/// One problem with a data file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportProblem {
    /// 1-based line; `None` for the whole file, or a document without lines of its own.
    pub line: Option<usize>,
    /// What is wrong.
    pub message: String,
}

impl std::error::Error for ImportProblem {}

impl fmt::Display for ImportProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

fn whole(message: String) -> Vec<ImportProblem> {
    vec![ImportProblem {
        line: None,
        message,
    }]
}

/// An auction whose prices a file or an A44 document holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Auction {
    /// The single day-ahead coupling.
    Sdac,
    /// The second day-ahead auction of DE-LU and AT.
    Exaa,
    /// An intraday auction.
    Ida(Ida),
}

impl Auction {
    /// Every auction.
    pub const ALL: [Self; 5] = [
        Self::Sdac,
        Self::Exaa,
        Self::Ida(Ida::First),
        Self::Ida(Ida::Second),
        Self::Ida(Ida::Third),
    ];

    /// `sdac`, `exaa`, `ida1`, `ida2` or `ida3`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sdac => "sdac",
            Self::Exaa => "exaa",
            Self::Ida(a) => a.name(),
        }
    }

    /// How an A44 document tells it apart: the contract type and the classification sequence. The
    /// platform numbers day-ahead and intraday auctions alike, so neither is enough alone.
    #[must_use]
    pub const fn a44(self) -> (entsoe::ContractType, u32) {
        use entsoe::ContractType::{DailyContract, IntradayContract};
        match self {
            Self::Sdac => (DailyContract, 1),
            Self::Exaa => (DailyContract, 2),
            Self::Ida(Ida::First) => (IntradayContract, 1),
            Self::Ida(Ida::Second) => (IntradayContract, 2),
            Self::Ida(Ida::Third) => (IntradayContract, 3),
        }
    }
}

impl fmt::Display for Auction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Auction {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|a| a.name() == s)
            .ok_or_else(|| format!("{s:?} must be {}", Self::ALL.map(Self::name).join(", ")))
    }
}

/// The prices of one day, in time order.
pub type DayPrices = Vec<(OffsetDateTime, EurPerMwh)>;

#[derive(Debug, Clone)]
struct Row {
    start: OffsetDateTime,
    price: EurPerMwh,
    line: Option<usize>,
    /// The market time unit its series states; a CSV states none.
    resolution: Option<entsoe::Resolution>,
}

/// A price file read once, its days taken one by one.
#[derive(Debug, Clone)]
pub struct PriceFile {
    /// In time order; rows of the same start keep the file's order.
    rows: Vec<Row>,
    /// What an A44 document holds, for the message when nothing in it fits.
    held: Option<(Auction, BTreeSet<String>)>,
}

impl PriceFile {
    /// Reads a strict CSV.
    ///
    /// # Errors
    /// Every line that is not a price, in line order.
    pub fn csv(text: &str) -> Result<Self, Vec<ImportProblem>> {
        let mut problems = Vec::new();
        let mut rows = Vec::new();
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut lines = text.lines().enumerate();
        match lines.next() {
            Some((_, h)) if h.trim() == "start_utc,price_eur_mwh" => {}
            _ => problems.push(ImportProblem {
                line: Some(1),
                message: "header must be `start_utc,price_eur_mwh`".into(),
            }),
        }
        for (i, raw) in lines {
            let raw = raw.trim();
            if raw.is_empty() {
                continue;
            }
            let line = Some(i + 1);
            match csv_row(raw) {
                Ok((start, price)) => rows.push(Row {
                    start,
                    price,
                    line,
                    resolution: None,
                }),
                Err(message) => problems.push(ImportProblem { line, message }),
            }
        }
        if problems.is_empty() {
            rows.sort_by_key(|r| r.start);
            Ok(Self { rows, held: None })
        } else {
            Err(problems)
        }
    }

    /// Reads one auction of an ENTSO-E A44 document, as published (exact decimals, nothing merged).
    /// A series without a contract type counts as day-ahead, one without a sequence as the first.
    ///
    /// # Errors
    /// The platform's acknowledgement (no data, refused), a document the reader refuses (with
    /// series, Period and position), or a price that is not a plain decimal.
    pub fn a44(text: &str, auction: Auction) -> Result<Self, Vec<ImportProblem>> {
        let reader = match entsoe::xml::read(text.as_bytes()) {
            Ok(entsoe::xml::Response::Series(r)) => r,
            Ok(entsoe::xml::Response::NoData(a)) => {
                return Err(whole(format!("the platform has no data: {}", a.text)));
            }
            Ok(entsoe::xml::Response::Refused(a)) => {
                return Err(whole(format!("the platform refused the query: {}", a.text)));
            }
            Err(e) => return Err(whole(format!("not an A44 price document: {e}"))),
        };
        let mut held = BTreeSet::new();
        let mut rows = Vec::new();
        for series in reader {
            let series = series.map_err(|e| whole(format!("not an A44 price document: {e}")))?;
            let contract = series
                .contract_type
                .unwrap_or(entsoe::ContractType::DailyContract);
            let key = (contract, series.sequence.unwrap_or(1));
            let name = Auction::ALL.into_iter().find(|a| a.a44() == key);
            let resolution = series.resolution();
            held.insert(format!(
                "{} at {}",
                name.map_or_else(
                    || format!("contract {} sequence {}", key.0, key.1),
                    |a| a.to_string()
                ),
                resolution.map_or_else(|| "mixed resolutions".to_owned(), |r| r.to_string())
            ));
            if name != Some(auction) || resolution.is_none() {
                continue;
            }
            for p in series.points() {
                let start = OffsetDateTime::from_unix_timestamp(p.start.as_second())
                    .map_err(|e| whole(format!("not an A44 price document: {e}")))?;
                let price = flexpool_core::parse_plain(&p.value.to_string()).ok_or_else(|| {
                    whole(format!("{} at {} is not a decimal price", p.value, p.start))
                })?;
                rows.push(Row {
                    start,
                    price: EurPerMwh::new(price),
                    line: None,
                    resolution,
                });
            }
        }
        rows.sort_by_key(|r| r.start);
        Ok(Self {
            rows,
            held: Some((auction, held)),
        })
    }

    /// Every price with its start and its line, in time order, unchecked against any day.
    pub fn rows(&self) -> impl Iterator<Item = (OffsetDateTime, EurPerMwh, Option<usize>)> + '_ {
        self.rows.iter().map(|r| (r.start, r.price, r.line))
    }

    /// The prices of `day` from `from` on, at `minutes` resolution within `limits`: every interval
    /// once, or `None` when the file holds nothing of them. The day-ahead prices the whole day.
    ///
    /// # Errors
    /// Every problem with the day, in time order, then the intervals that are missing.
    pub fn day(
        &self,
        day: &BusinessDay,
        from: OffsetDateTime,
        minutes: u16,
        limits: (EurPerMwh, EurPerMwh),
    ) -> Result<Option<DayPrices>, Vec<ImportProblem>> {
        let want = entsoe::Resolution::Minutes(u32::from(minutes));
        let first = self.rows.partition_point(|r| r.start < from);
        let end = self.rows.partition_point(|r| r.start < day.end());
        let rows: Vec<&Row> = self.rows[first.min(end)..end]
            .iter()
            .filter(|r| r.resolution.is_none_or(|m| m == want))
            .collect();
        if rows.is_empty() {
            return Ok(None);
        }
        let step = Duration::minutes(i64::from(minutes));
        let mut expected = BTreeSet::new();
        let mut t = from;
        while t < day.end() {
            expected.insert(t);
            t += step;
        }
        let mut problems = Vec::new();
        for r in &rows {
            let start = instant(r.start);
            if !expected.remove(&r.start) {
                problems.push(ImportProblem {
                    line: r.line,
                    message: if (r.start - day.start()).whole_seconds() % step.whole_seconds() == 0
                    {
                        format!("duplicate interval {start}")
                    } else {
                        format!(
                            "{start} is not a {minutes}-minute interval of {}",
                            day.date()
                        )
                    },
                });
            }
            if r.price < limits.0 || r.price > limits.1 {
                problems.push(ImportProblem {
                    line: r.line,
                    message: format!(
                        "price {} at {start} is outside the limits {} … {} in force",
                        r.price, limits.0, limits.1
                    ),
                });
            }
        }
        problems.extend(expected.into_iter().map(|missing| ImportProblem {
            line: None,
            message: format!("missing interval {} of {}", instant(missing), day.date()),
        }));
        if problems.is_empty() {
            Ok(Some(rows.iter().map(|r| (r.start, r.price)).collect()))
        } else {
            Err(problems)
        }
    }

    /// Why [`PriceFile::day`] found nothing of `day`, naming what the file holds instead.
    #[must_use]
    pub fn without(&self, day: &BusinessDay, minutes: u16) -> Vec<ImportProblem> {
        let berlin = |r: &Row| flexpool_core::calendar::to_berlin(r.start).date();
        let span = match (self.rows.first(), self.rows.last()) {
            (Some(a), Some(b)) if berlin(a) == berlin(b) => Some(berlin(a).to_string()),
            (Some(a), Some(b)) => Some(format!("{} to {}", berlin(a), berlin(b))),
            _ => None,
        };
        let day = day.date();
        whole(match &self.held {
            Some((auction, held)) => {
                let held = if held.is_empty() {
                    "no series".to_owned()
                } else {
                    held.iter().cloned().collect::<Vec<_>>().join(", ")
                };
                let span = span.map_or_else(String::new, |s| {
                    format!("; its {auction} prices are for {s}")
                });
                format!(
                    "no {auction} series at {minutes} minutes for {day}; the document holds {held}{span}"
                )
            }
            None => format!(
                "no prices for {day}; the file holds {}",
                span.unwrap_or_else(|| "none".to_owned())
            ),
        })
    }
}

fn csv_row(raw: &str) -> Result<(OffsetDateTime, EurPerMwh), String> {
    let (start, price) = raw
        .split_once(',')
        .ok_or_else(|| format!("expected `start_utc,price_eur_mwh`, got {raw:?}"))?;
    let start = OffsetDateTime::parse(start.trim(), &Rfc3339)
        .ok()
        .and_then(|t| t.checked_to_offset(time::UtcOffset::UTC))
        .ok_or_else(|| format!("{start:?} is not an RFC 3339 instant"))?;
    let price = flexpool_core::parse_plain(price.trim())
        .ok_or_else(|| format!("{:?} is not a decimal price", price.trim()))?;
    Ok((start, EurPerMwh::new(price)))
}

fn instant(t: OffsetDateTime) -> String {
    t.format(&Rfc3339).unwrap_or_else(|_| t.to_string())
}

/// `rows` as the strict CSV that [`PriceFile::csv`] reads.
#[must_use]
pub fn to_csv(rows: &[(OffsetDateTime, EurPerMwh)]) -> String {
    use fmt::Write as _;
    let mut csv = String::from("start_utc,price_eur_mwh\n");
    for (start, price) in rows {
        let _ = writeln!(csv, "{},{}", instant(*start), price.value());
    }
    csv
}
