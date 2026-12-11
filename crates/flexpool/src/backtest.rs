//! `flexpool backtest`: what a battery would have earned on past days, day-ahead and intraday, with
//! the daemon's own planning. Every decision reads only the prices published when it was due.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};

use clap::{Args, ValueEnum};
use flexpool_core::BusinessDay;
use flexpool_forecast::{DEFAULT_MODEL, Models, WINDOW_DAYS};
use flexpool_plan::{DayTrack, PlanError, Risk, Storage, Terms, Traded, track};
use flexpool_rules::{Ida, RuleBook};
use flexpool_sim::Auctions;
use flexpool_sim::import::PriceFile;

use crate::problems;

#[derive(Debug, Args)]
pub struct Options {
    /// Day-ahead price CSV (`start_utc,price_eur_mwh`): the days to trade and 28 before them.
    day_ahead: PathBuf,
    /// Price CSV of the first intraday auction. A day it does not hold was cancelled.
    #[arg(long)]
    ida1: Option<PathBuf>,
    /// Price CSV of the second intraday auction.
    #[arg(long)]
    ida2: Option<PathBuf>,
    /// Price CSV of the third intraday auction.
    #[arg(long)]
    ida3: Option<PathBuf>,
    /// Days to trade, the last ones of the file.
    #[arg(long, default_value_t = 365, value_parser = clap::value_parser!(u16).range(1..=1464))]
    days: u16,
    /// The battery's power, MW.
    #[arg(long, default_value_t = 10.0, value_parser = positive)]
    power: f64,
    /// Its energy, MWh.
    #[arg(long, default_value_t = 20.0, value_parser = positive)]
    energy: f64,
    /// Round-trip efficiency, percent.
    #[arg(long, default_value_t = 88, value_parser = clap::value_parser!(u8).range(50..=100))]
    round_trip: u8,
    /// Cost per MWh discharged, €.
    #[arg(long, default_value_t = 0, value_parser = clap::value_parser!(u16).range(..=1000))]
    cycle_cost: u16,
    /// How much the worst scenarios weigh.
    #[arg(long, value_enum, default_value_t = Weight::Balanced)]
    risk: Weight,
    /// The least expected gain for an intraday auction to be traded, €.
    #[arg(long, default_value_t = 50)]
    min_gain: u32,
    /// Built-in model of the day-ahead forecast.
    #[arg(long, default_value = DEFAULT_MODEL)]
    model: String,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Weight {
    Neutral,
    Balanced,
    Cautious,
}

impl From<Weight> for Risk {
    fn from(w: Weight) -> Self {
        match w {
            Weight::Neutral => Self::Neutral,
            Weight::Balanced => Self::Balanced,
            Weight::Cautious => Self::Cautious,
        }
    }
}

fn positive(s: &str) -> Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| (0.1..=10_000.0).contains(v))
        .ok_or_else(|| "must be from 0.1 to 10000".to_owned())
}

pub fn run(o: &Options) -> ExitCode {
    match backtest(o) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err((file, ps)) => problems(&file, &ps),
    }
}

type Failure = (PathBuf, Vec<String>);

fn read(path: &Path) -> Result<PriceFile, Failure> {
    flexpool_files::read_capped_utf8(path, flexpool_files::MAX_SCENARIO_BYTES)
        .map_err(|e| vec![e])
        .and_then(|text| PriceFile::csv(&text).map_err(shown))
        .map_err(|ps| (path.to_owned(), ps))
}

fn shown(ps: Vec<flexpool_sim::import::ImportProblem>) -> Vec<String> {
    ps.iter().map(ToString::to_string).collect()
}

fn backtest(o: &Options) -> Result<String, Failure> {
    let here = |ps: Vec<String>| (o.day_ahead.clone(), ps);
    let one = |e: String| here(vec![e]);
    if !Models::new(&[]).names().contains(&o.model) {
        return Err(one(format!(
            "no model {:?}; built in are {}",
            o.model,
            Models::new(&[]).names().join(", ")
        )));
    }
    let rules = RuleBook::bundled()
        .map_err(|ps| here(ps.iter().map(ToString::to_string).collect::<Vec<_>>()))?;
    let day_ahead = read(&o.day_ahead)?;
    let mut intraday = [const { None }; 3];
    let paths = [&o.ida1, &o.ida2, &o.ida3];
    for (file, path) in intraday.iter_mut().zip(paths) {
        *file = path.as_deref().map(read).transpose()?;
    }
    let (auctions, held) = prices(&rules, &day_ahead, &intraday, o)?;
    // The first days only teach the forecasts.
    let learn = usize::try_from(WINDOW_DAYS).unwrap_or(0);
    let days = held.get(learn..).unwrap_or_default();
    let days = &days[days.len().saturating_sub(usize::from(o.days))..];
    if days.is_empty() {
        return Err(one(format!(
            "{} day(s) of prices: the forecasts learn from {learn} before the first one traded",
            held.len()
        )));
    }
    let storage = [Storage {
        power_mw: o.power,
        energy_mwh: o.energy,
        round_trip: f64::from(o.round_trip) / 100.0,
        cycle_cost: f64::from(o.cycle_cost),
    }];
    let terms = Terms {
        models: Models::new(&[]),
        model: &o.model,
        risk: o.risk.into(),
        min_gain: f64::from(o.min_gain),
    };
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(day) = days.get(next.fetch_add(1, Ordering::Relaxed)) {
            match track(&auctions, &rules, *day, &storage, &terms) {
                Ok(t) => done.push(t),
                // A gap in the file leaves the days after it without the history a model needs.
                Err(PlanError::Forecast(_)) => {}
                Err(e) => return Err(format!("{day}: {e}")),
            }
        }
        Ok::<_, String>(done)
    };
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut tracks = std::thread::scope(|s| {
        let running: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        let mut all = Vec::new();
        for r in running {
            all.extend(r.join().map_err(|_| "a worker stopped".to_owned())??);
        }
        Ok::<_, String>(all)
    })
    .map_err(one)?;
    tracks.sort_by_key(|t| t.day);
    if tracks.is_empty() {
        return Err(one(format!("no day has the prices {} needs", o.model)));
    }
    let mut out = report(o, &tracks, &intraday);
    let skipped = days.len() - tracks.len();
    if skipped > 0 {
        out.push_str(&format!(
            "{skipped} day(s) skipped: the days before them lack the prices {} needs.\n",
            o.model
        ));
    }
    Ok(out)
}

/// Every auction's prices and the days that have day-ahead ones.
fn prices(
    rules: &RuleBook,
    day_ahead: &PriceFile,
    intraday: &[Option<PriceFile>; 3],
    o: &Options,
) -> Result<(Auctions, Vec<time::Date>), Failure> {
    let fail = |path: &Path, e: String| (path.to_owned(), vec![e]);
    let file = o.day_ahead.as_path();
    let date = |t| flexpool_core::calendar::to_berlin(t).date();
    let mut rows = day_ahead.rows().map(|r| date(r.0));
    let Some(first) = rows.next() else {
        return Err(fail(file, "no prices".to_owned()));
    };
    let last = rows.last().unwrap_or(first);
    let mut auctions = Auctions::default();
    let mut held = Vec::new();
    let mut day = first;
    while day <= last {
        let d = BusinessDay::new(day).map_err(|e| fail(file, e.to_string()))?;
        let missing = |e: flexpool_rules::Missing| fail(file, e.to_string());
        let (minutes, _) = rules.da_mtu(day).map_err(missing)?;
        let (lo, hi, _) = rules.da_price_limits(day).map_err(missing)?;
        let (published, _) = rules.gate("da.publication", day).map_err(missing)?;
        let rows = day_ahead
            .day(&d, d.start(), minutes, (lo, hi))
            .map_err(|ps| (file.to_owned(), shown(ps)))?;
        if let Some(rows) = rows {
            auctions.add_day_ahead(&rows, minutes, published);
            held.push(day);
        }
        auctions
            .add_intraday_files(rules, intraday, &d)
            .map_err(|ps| (PathBuf::from("the intraday prices"), shown(ps)))?;
        let Some(next) = day.next_day() else { break };
        day = next;
    }
    Ok((auctions, held))
}

/// Mean, half the width of its 95 % interval, and the mean without the best and worst 2 %.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "at most 1464 days"
)]
fn means(values: &mut [f64]) -> (f64, f64, f64) {
    values.sort_by(f64::total_cmp);
    let n = values.len() as f64;
    let mean = |v: &[f64]| v.iter().sum::<f64>() / (v.len().max(1) as f64);
    let m = mean(values);
    let variance = values.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n - 1.0).max(1.0);
    let cut = (n * 0.02) as usize;
    (
        m,
        1.96 * (variance / n.max(1.0)).sqrt(),
        mean(&values[cut..values.len() - cut]),
    )
}

fn report(o: &Options, tracks: &[DayTrack], files: &[Option<PriceFile>; 3]) -> String {
    let mut out = String::new();
    let (first, last) = match tracks {
        [a, .., b] => (a.day, b.day),
        [a] => (a.day, a.day),
        [] => return out,
    };
    let _ = writeln!(
        out,
        "{} days, {first} to {last}: {} MW, {} MWh, {}, {}",
        tracks.len(),
        o.power,
        o.energy,
        o.model,
        Risk::from(o.risk).name()
    );
    let _ = writeln!(
        out,
        "{:<10}{:>6}{:>8}{:>11}{:>9}{:>11}{:>11}{:>12}",
        "", "held", "traded", "€/day", "± 95 %", "trimmed", "expected", "won–lost"
    );
    let mut line = |name: &str, traded: &[Traded], expected: bool| {
        let (mut earned, count): (Vec<f64>, usize) = (
            traded.iter().map(|t| t.earned).collect(),
            traded.iter().filter(|t| t.orders > 0).count(),
        );
        let (mean, half, trimmed) = means(&mut earned);
        let (hoped, ..) = means(&mut traded.iter().map(|t| t.expected).collect::<Vec<_>>());
        let won = traded.iter().filter(|t| t.earned > 0.0).count();
        let lost = traded.iter().filter(|t| t.earned < 0.0).count();
        let hoped = if expected {
            format!("{hoped:.0}")
        } else {
            "–".to_owned()
        };
        let _ = writeln!(
            out,
            "{name:<10}{:>6}{count:>8}{mean:>11.0}{half:>9.0}{trimmed:>11.0}{hoped:>11}{:>12}",
            traded.len(),
            format!("{won}–{lost}")
        );
    };
    let day_ahead: Vec<Traded> = tracks
        .iter()
        .map(|t| Traded {
            earned: t.day_ahead,
            orders: 1,
            expected: 0.0,
        })
        .collect();
    line("day-ahead", &day_ahead, false);
    for a in Ida::ALL {
        if files[a.index()].is_some() {
            let days: Vec<Traded> = tracks
                .iter()
                .filter_map(|t| t.intraday[a.index()])
                .collect();
            line(a.label(), &days, true);
        }
    }
    out.push_str(
        "Paper results: orders fill at the auction's price and move no market. \
         Intraday rows are what the auction added.\n",
    );
    out
}
