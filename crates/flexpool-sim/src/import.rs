//! Strict import of a day's day-ahead prices (market-replay/SR-002).
//!
//! Two formats. **CSV**: a header `start_utc,price_eur_mwh`, then one row per market time unit of
//! the day, the start as RFC 3339 UTC and the price with a decimal point. **ENTSO-E A44**: the
//! Transparency Platform's day-ahead price document (12.1.D) as downloaded, read by `entsoe`'s
//! bounded reader; one auction is taken by its classification sequence (1 the SDAC coupling, 2 the
//! second auction, EXAA for DE-LU and AT) and the series at the day's market time unit. Series are
//! never merged: two of them for the same interval are a duplicate.
//!
//! Gaps, duplicates, misaligned starts, non-numeric values and prices outside the limits in force
//! are refused. Nothing is interpolated.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use flexpool_core::{BusinessDay, EurPerMwh};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

/// One problem with a data file.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct ImportProblem {
    /// 1-based line, 0 for the whole file.
    pub line: usize,
    /// What is wrong.
    pub message: String,
}

/// Parses `text` as the prices of `day` at `minutes` resolution within `limits`.
///
/// # Errors
/// Every problem found, in line order.
pub fn day_ahead_csv(
    text: &str,
    day: &BusinessDay,
    minutes: u16,
    limits: (EurPerMwh, EurPerMwh),
) -> Result<Vec<(OffsetDateTime, EurPerMwh)>, Vec<ImportProblem>> {
    let mut problems = Vec::new();
    let mut rows = Vec::new();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines().enumerate();
    match lines.next() {
        Some((_, h)) if h.trim() == "start_utc,price_eur_mwh" => {}
        _ => problems.push(ImportProblem {
            line: 1,
            message: "header must be `start_utc,price_eur_mwh`".into(),
        }),
    }
    let step = Duration::minutes(i64::from(minutes));
    let mut expected = BTreeSet::new();
    let mut t = day.start();
    while t < day.end() {
        expected.insert(t);
        t += step;
    }
    let mut seen = BTreeSet::new();
    for (i, raw) in lines {
        let line = i + 1;
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let Some((start, price)) = raw.split_once(',') else {
            problems.push(ImportProblem {
                line,
                message: format!("expected `start_utc,price_eur_mwh`, got {raw:?}"),
            });
            continue;
        };
        let start = match OffsetDateTime::parse(start.trim(), &Rfc3339) {
            Ok(s) => s.to_offset(time::UtcOffset::UTC),
            Err(_) => {
                problems.push(ImportProblem {
                    line,
                    message: format!("{start:?} is not an RFC 3339 instant"),
                });
                continue;
            }
        };
        let price = match flexpool_core::parse_plain(price.trim()) {
            Some(p) => EurPerMwh::new(p),
            None => {
                problems.push(ImportProblem {
                    line,
                    message: format!("{:?} is not a decimal price", price.trim()),
                });
                continue;
            }
        };
        if !expected.contains(&start) {
            problems.push(ImportProblem {
                line,
                message: format!(
                    "{start} is not a {minutes}-minute interval of {}",
                    day.date()
                ),
            });
        } else if !seen.insert(start) {
            problems.push(ImportProblem {
                line,
                message: format!("duplicate interval {start}"),
            });
        }
        if price < limits.0 || price > limits.1 {
            problems.push(ImportProblem {
                line,
                message: format!(
                    "price {price} is outside the limits {} … {} in force",
                    limits.0, limits.1
                ),
            });
        }
        rows.push((start, price));
    }
    for missing in expected.difference(&seen) {
        problems.push(ImportProblem {
            line: 0,
            message: format!("missing interval {missing}"),
        });
    }
    if problems.is_empty() {
        rows.sort_by_key(|(s, _)| *s);
        Ok(rows)
    } else {
        Err(problems)
    }
}

/// The day-ahead coupling (SDAC): classification sequence 1.
pub const SDAC: u32 = 1;

/// Converts an ENTSO-E A44 document to the strict CSV of [`day_ahead_csv`]: the series of auction
/// `sequence` at `minutes` resolution, the points of `day` only, as published (exact decimals, no
/// interpolation, nothing merged). A series without a classification sequence counts as
/// [`SDAC`].
///
/// # Errors
/// The platform's acknowledgement (no data, refused), a document the reader refuses (with series,
/// Period and position), or no series of the auction at the resolution, naming what the document
/// holds instead.
pub fn a44_to_csv(
    text: &str,
    day: &BusinessDay,
    minutes: u16,
    sequence: u32,
) -> Result<String, Vec<ImportProblem>> {
    let whole = |message: String| vec![ImportProblem { line: 0, message }];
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
    let (start, end) = (day.start().unix_timestamp(), day.end().unix_timestamp());
    let want = entsoe::Resolution::Minutes(u32::from(minutes));
    let mut held = BTreeSet::new();
    let mut csv = String::from("start_utc,price_eur_mwh\n");
    let mut taken = 0usize;
    for series in reader {
        let series = series.map_err(|e| whole(format!("not an A44 price document: {e}")))?;
        let seq = series.sequence.unwrap_or(SDAC);
        let resolution = series.resolution();
        held.insert(format!(
            "sequence {seq} at {}",
            resolution.map_or_else(|| "mixed resolutions".to_owned(), |r| r.to_string())
        ));
        if seq != sequence || resolution != Some(want) {
            continue;
        }
        taken += 1;
        for p in series.points() {
            let at = p.start.as_second();
            if at < start || at >= end {
                continue;
            }
            let _ = writeln!(csv, "{},{}", p.start, p.value);
        }
    }
    if taken == 0 {
        let held: Vec<_> = held.into_iter().collect();
        return Err(whole(format!(
            "no series of sequence {sequence} at {minutes} minutes; the document holds {}",
            if held.is_empty() {
                "no series".to_owned()
            } else {
                held.join(", ")
            }
        )));
    }
    Ok(csv)
}

/// Parses an ENTSO-E A44 document as the prices of `day`: [`a44_to_csv`], then every check of
/// [`day_ahead_csv`]. A problem names its interval, never a line of the intermediate CSV.
///
/// # Errors
/// Every problem found.
pub fn day_ahead_a44(
    text: &str,
    day: &BusinessDay,
    minutes: u16,
    limits: (EurPerMwh, EurPerMwh),
    sequence: u32,
) -> Result<Vec<(OffsetDateTime, EurPerMwh)>, Vec<ImportProblem>> {
    let csv = a44_to_csv(text, day, minutes, sequence)?;
    day_ahead_csv(&csv, day, minutes, limits).map_err(|ps| {
        ps.into_iter()
            .map(|p| ImportProblem {
                line: 0,
                message: p.message,
            })
            .collect()
    })
}
