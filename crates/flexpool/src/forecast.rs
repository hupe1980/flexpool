//! `flexpool forecast`: the built-in price models on a price CSV, offline. No rules and no price
//! limits apply: any zone on Central European Time can be read.

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};
use flexpool_forecast::probcast::jiff::{Timestamp, civil::Date, tz::TimeZone};
use flexpool_forecast::probcast::{Board, Cutoff, Day, Ensemble, Levels, Metric, Series};
use flexpool_forecast::{ENSEMBLE, Forecaster, LEVELS, Model};
use flexpool_sim::import::PriceFile;
use rust_decimal::prelude::ToPrimitive;

use crate::{EXIT_PROBLEMS, problems};

/// The longest span of days a price CSV may cover: four years, and then some.
const MAX_SPAN_DAYS: i64 = 1500;
/// Every forecast is made at 11:30 the day before, from the prices of the days up to that one.
const CUTOFF: Cutoff = Cutoff::Prices(11, 30);
/// The grid the prices are read on, minutes.
const STEP: u16 = 15;

#[derive(Debug, Subcommand)]
pub enum ForecastAction {
    /// Forecast the day after the last one in a price CSV: nine deciles per market time unit.
    Day {
        /// Price CSV (`start_utc,price_eur_mwh`), or - for standard input. 28 days are enough.
        #[arg(default_value = "-")]
        file: PathBuf,
        /// Built-in model: ridge, blend, climatology, naive-day, naive-week or ensemble.
        #[arg(long, default_value = flexpool_forecast::RIDGE)]
        model: String,
    },
    /// Score every built-in model on the last days of a price CSV, each day forecast from the days
    /// before it, and say which differences are real.
    Board {
        /// Price CSV (`start_utc,price_eur_mwh`), or - for standard input.
        #[arg(default_value = "-")]
        file: PathBuf,
        /// Days to score.
        #[arg(long, default_value_t = 28, value_parser = clap::value_parser!(u16).range(1..=1464))]
        days: u16,
        /// What to rank by.
        #[arg(long, value_enum, default_value_t = RankBy::Mae)]
        by: RankBy,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RankBy {
    /// Mean absolute error of the median.
    Mae,
    /// Weighted interval score: the whole distribution.
    Wis,
}

pub fn run(action: &ForecastAction) -> ExitCode {
    let (file, answer) = match action {
        ForecastAction::Day { file, model } => (file, day(file, model)),
        ForecastAction::Board { file, days, by } => (file, board(file, usize::from(*days), *by)),
    };
    match answer {
        Ok(text) => match std::io::stdout().lock().write_all(text.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            // A closed pipe (`| head`) is the reader's choice.
            Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("✗ cannot write: {e}");
                ExitCode::from(EXIT_PROBLEMS)
            }
        },
        Err(ps) => {
            let what = if is_stdin(file) {
                Path::new("standard input")
            } else {
                file
            };
            problems(what, &ps)
        }
    }
}

fn day(file: &Path, model: &str) -> Result<String, Vec<String>> {
    let prices = Prices::read(file)?;
    let last = prices.days.last().ok_or_else(|| one("no prices"))?;
    let day = last.next().map_err(one)?;
    let minutes = prices.units.last().copied().unwrap_or(STEP);
    let day = Day::new(day.date(), day.tz().clone(), minutes).map_err(one)?;
    let members = Model::ALL;
    let ensemble = ensemble(&members);
    let model: &dyn Forecaster = if model == ENSEMBLE {
        &ensemble
    } else {
        members
            .iter()
            .find(|m| m.name() == model)
            .ok_or_else(|| one(format!("no model {model:?}; built in are {}", names())))?
    };
    let levels = Levels::deciles();
    let task = CUTOFF.task(prices.series()?, &day, &levels).map_err(one)?;
    let q = model.forecast(&task).map_err(one)?;
    let mut out = String::from("start_utc");
    for l in LEVELS {
        out += &format!(",q{:.0}", l * 100.0);
    }
    out.push('\n');
    for (start, row) in day.starts().zip(q.rows()) {
        out += &start.to_string();
        for v in row {
            // Adding 0 turns a rounded -0.00 into 0.00.
            out += &format!(",{:.2}", (v * 100.0).round() / 100.0 + 0.0);
        }
        out.push('\n');
    }
    Ok(out)
}

fn board(file: &Path, days: usize, by: RankBy) -> Result<String, Vec<String>> {
    let prices = Prices::read(file)?;
    let scored = &prices.days[prices.days.len().saturating_sub(days)..];
    let members = Model::ALL;
    let ensemble = ensemble(&members);
    let mut models: Vec<&dyn Forecaster> = members.iter().map(|m| m as &dyn Forecaster).collect();
    models.push(&ensemble);
    let mut board = Board::new();
    board
        .run(
            "price",
            &models,
            prices.series()?,
            scored,
            &Levels::deciles(),
            CUTOFF,
        )
        .map_err(one)?;
    let ranking = board
        .rank(match by {
            RankBy::Mae => Metric::Mae,
            RankBy::Wis => Metric::Wis,
        })
        .map_err(one)?;
    if ranking.rows.iter().all(|r| r.days == 0) {
        return Err(one(
            "no day could be scored: a model needs two to four weeks of prices before it",
        ));
    }
    Ok(ranking.to_string())
}

fn ensemble(members: &[Model]) -> Ensemble<'_> {
    Ensemble::new(members.iter().map(|m| m as &dyn Forecaster).collect())
}

fn names() -> String {
    let mut names: Vec<&str> = Model::ALL.iter().map(|m| m.name()).collect();
    names.push(ENSEMBLE);
    names.join(", ")
}

fn one(e: impl ToString) -> Vec<String> {
    vec![e.to_string()]
}

fn is_stdin(file: &Path) -> bool {
    file == Path::new("-")
}

/// A price CSV on a quarter-hour grid, NaN where it has no price.
struct Prices {
    days: Vec<Day>,
    /// Market time unit of each day, minutes.
    units: Vec<u16>,
    start: Timestamp,
    values: Vec<f64>,
}

impl Prices {
    fn read(file: &Path) -> Result<Self, Vec<String>> {
        let text = if is_stdin(file) {
            let cap = flexpool_files::MAX_SCENARIO_BYTES;
            let mut text = String::new();
            std::io::stdin()
                .lock()
                .take(cap + 1)
                .read_to_string(&mut text)
                .map_err(one)?;
            if text.len() as u64 > cap {
                return Err(one(format!("more than {cap} bytes")));
            }
            text
        } else {
            flexpool_files::read_capped_utf8(file, flexpool_files::MAX_SCENARIO_BYTES)
                .map_err(one)?
        };
        let rows = PriceFile::csv(&text)
            .map_err(|ps| ps.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        Self::on_grid(&rows)
    }

    fn on_grid(file: &PriceFile) -> Result<Self, Vec<String>> {
        let at = |t: time::OffsetDateTime| Timestamp::from_second(t.unix_timestamp()).map_err(one);
        let tz = TimeZone::get("Europe/Berlin").map_err(one)?;
        let mut rows = file.rows();
        let first = rows.next().ok_or_else(|| one("no prices"))?.0;
        let last = rows.last().map_or(first, |r| r.0);
        let date = |t| Ok::<Date, Vec<String>>(at(t)?.to_zoned_datetime(tz.clone()).date());
        let (from, to) = (date(first)?, date(last)?);
        // Checked before the grid is made: two far instants must not allocate what lies between.
        if MAX_SPAN_DAYS * 86_400 < (last - first).whole_seconds() {
            return Err(one(format!(
                "prices from {from} to {to}: at most {MAX_SPAN_DAYS} days are read"
            )));
        }
        let days = Day::range(from, to, &tz, STEP).map_err(one)?;
        let start = days.first().ok_or_else(|| one("no prices"))?.start();
        let cells: usize = days.iter().map(Day::len).sum();
        let mut values = vec![f64::NAN; cells];
        let mut units = Vec::with_capacity(days.len());
        let mut by_day: BTreeMap<Date, Vec<(usize, f64)>> = BTreeMap::new();
        let mut bad = Vec::new();
        let mut before = None;
        for (t, price, line) in file.rows() {
            let line = line.map_or_else(String::new, |l| format!("line {l}: "));
            let offset = at(t)?.duration_since(start).as_secs();
            if t.nanosecond() != 0 || offset % (i64::from(STEP) * 60) != 0 {
                bad.push(format!("{line}{t} does not start a quarter hour"));
                continue;
            }
            if before == Some(t) {
                bad.push(format!("{line}duplicate interval {t}"));
                continue;
            }
            before = Some(t);
            let cell = usize::try_from(offset / (i64::from(STEP) * 60)).map_err(one)?;
            let price = price.value().to_f64().ok_or_else(|| one("a price"))?;
            by_day.entry(date(t)?).or_default().push((cell, price));
        }
        if !bad.is_empty() {
            return Err(bad);
        }
        for d in &days {
            let rows = by_day.remove(&d.date()).unwrap_or_default();
            // A day's market time unit is the largest of 60, 30 and 15 minutes its starts fit.
            let origin =
                usize::try_from(d.start().duration_since(start).as_secs() / 900).map_err(one)?;
            let width = [4, 2, 1]
                .into_iter()
                .find(|w| rows.iter().all(|(c, _)| (c - origin) % w == 0))
                .unwrap_or(1);
            for (cell, price) in rows {
                for v in values.iter_mut().skip(cell).take(width) {
                    *v = price;
                }
            }
            units.push(STEP * u16::try_from(width).unwrap_or(1));
        }
        if let Some(d) = days.last()
            && values[cells - 1].is_nan()
        {
            return Err(one(format!(
                "the prices end within {}: give whole days",
                d.date()
            )));
        }
        Ok(Self {
            days,
            units,
            start,
            values,
        })
    }

    fn series(&self) -> Result<Series<'_>, Vec<String>> {
        Series::new(self.start, STEP, &self.values).map_err(one)
    }
}
