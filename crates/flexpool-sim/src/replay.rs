//! One scenario day replayed: rules, clock and bitemporal market data together.

use std::fmt::Write as _;

use flexpool_core::{BusinessDay, EurPerMwh};
use flexpool_rules::{Entry, RuleBook};
use rust_decimal::Decimal;
use time::OffsetDateTime;

use crate::clock::{Clock, Event, EventKind};
use crate::import::{DayPrices, ImportProblem, PriceFile};
use crate::scenario::{MAX_HISTORY_DAYS, MarketSource, Scenario};
use crate::series::{Series, View};
use crate::synthetic;

/// An instant as Berlin local time with its offset, e.g. `2025-10-01 12:00 +02:00` — how
/// operators read gate times.
#[must_use]
pub fn berlin(t: OffsetDateTime) -> String {
    let local = flexpool_core::calendar::to_berlin(t);
    let fmt = time::macros::format_description!(
        "[year]-[month]-[day] [hour]:[minute] [offset_hour sign:mandatory]:[offset_minute]"
    );
    local.format(fmt).unwrap_or_else(|_| t.to_string())
}

/// Why a replay could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplayError {
    /// A rule needed for the day is missing.
    #[error(transparent)]
    Rule(#[from] flexpool_rules::Missing),
    /// The calendar does not cover the day.
    #[error(transparent)]
    Calendar(#[from] flexpool_core::CalendarError),
    /// The data file is invalid.
    #[error("data file: {}", .0.iter().map(ToString::to_string).collect::<Vec<_>>().join("; "))]
    Data(Vec<ImportProblem>),
    /// A data file source but no data text was given.
    #[error("the scenario names a data file but none was loaded")]
    NoData,
}

/// The day-ahead result as known at an instant.
#[derive(Debug, Clone, serde::Serialize)]
pub struct DayAhead<'a> {
    /// The delivery day.
    pub day: time::Date,
    /// Market time unit in minutes.
    pub mtu_minutes: u16,
    /// The rule entry that set the time unit.
    pub mtu_rule: &'a Entry,
    /// When the prices became known.
    #[serde(with = "time::serde::rfc3339")]
    pub known_at: OffsetDateTime,
    /// The prices in time order.
    pub prices: Vec<&'a crate::series::Observation>,
}

/// A replayed scenario day.
#[derive(Debug, Clone)]
pub struct Replay {
    scenario: Scenario,
    rules: RuleBook,
    clock: Clock,
    prices: Series,
    /// The first intraday auction's results (IDA1), synthetic scenarios only (030).
    ida1: Series,
    /// The balancing capacity clearing prices per 4-hour block, FCR, aFRR⁺, aFRR⁻ (031).
    capacity: [Series; 3],
    /// Earlier days with prices, unbroken up to the replayed one.
    history_days: u16,
    day: BusinessDay,
    mtu: u16,
    publication: OffsetDateTime,
    ida1_publication: Option<OffsetDateTime>,
}

impl Replay {
    /// Builds the replay of `scenario`. `data` is the text of the scenario's data file, if any.
    ///
    /// # Errors
    /// [`ReplayError`] if a rule is missing for the day or the data is invalid.
    pub fn new(
        scenario: Scenario,
        rules: RuleBook,
        data: Option<&str>,
    ) -> Result<Self, ReplayError> {
        let day = BusinessDay::new(scenario.day)?;
        let (mtu, _) = rules.da_mtu(day.date())?;
        let (min, max, _) = rules.da_price_limits(day.date())?;
        let (step, _) = rules.granularity("da.price-granularity", day.date())?;
        let (publication, _) = rules.gate("da.publication", day.date())?;
        let file = match &scenario.market {
            MarketSource::Synthetic { .. } => None,
            MarketSource::File { path, sequence } => {
                let text = data.ok_or(ReplayError::NoData)?;
                let a44 = path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("xml"));
                let file = if a44 {
                    PriceFile::a44(text, *sequence)
                } else {
                    PriceFile::csv(text)
                };
                Some(file.map_err(ReplayError::Data)?)
            }
        };
        // One day's prices under its own rules; `None` when the file has none of it.
        let prices_of = |d: &BusinessDay,
                         m: u16,
                         step: flexpool_core::Granularity,
                         limits: (EurPerMwh, EurPerMwh)|
         -> Result<Option<DayPrices>, ReplayError> {
            match (&scenario.market, &file) {
                (MarketSource::Synthetic { seed, .. }, _) => {
                    Ok(Some(synthetic::day_ahead(d, m, *seed, step, limits)))
                }
                (_, Some(file)) => file.day(d, m, limits).map_err(ReplayError::Data),
                (_, None) => Ok(None),
            }
        };
        let rows = prices_of(&day, mtu, step, (min, max))?.ok_or_else(|| {
            file.as_ref().map_or(ReplayError::NoData, |f| {
                ReplayError::Data(f.without(&day, mtu))
            })
        })?;
        let mut prices = Series::new();
        let mut ida1 = Series::new();
        let ida1_publication = rules
            .gate("ida1.publication", day.date())
            .ok()
            .map(|(t, _)| t);
        // IDA1 results exist for synthetic days, at the day-ahead's resolution (030).
        let add_ida1 = |ida1: &mut Series,
                        d: &BusinessDay,
                        rows: &[(OffsetDateTime, EurPerMwh)],
                        m: u16,
                        st: flexpool_core::Granularity| {
            let (MarketSource::Synthetic { seed, .. }, Ok((published, _)), Ok((lo, hi, _))) = (
                &scenario.market,
                rules.gate("ida1.publication", d.date()),
                rules.price_limits("ida.price-limits", d.date()),
            ) else {
                return;
            };
            for (start, price) in synthetic::ida1(d, rows, *seed, st, (lo, hi)) {
                let _ = ida1.insert(start, m, price, published);
            }
        };
        add_ida1(&mut ida1, &day, &rows, mtu, step);
        // Balancing capacity results exist for synthetic days, each product known from its own
        // publication (031).
        let mut capacity: [Series; 3] = Default::default();
        let add_capacity = |capacity: &mut [Series; 3], d: &BusinessDay| {
            let (MarketSource::Synthetic { seed, .. }, Ok((fcr, _)), Ok((afrr, _)), Ok((st, _))) = (
                &scenario.market,
                rules.gate("fcr.publication", d.date()),
                rules.gate("afrr.publication", d.date()),
                rules.granularity("balancing.price-granularity", d.date()),
            ) else {
                return;
            };
            let starts = synthetic::blocks(d);
            for (i, (start, prices)) in synthetic::capacity(d, *seed, st).into_iter().enumerate() {
                let end = starts.get(i + 1).copied().unwrap_or_else(|| d.end());
                let minutes = u16::try_from((end - start).whole_minutes()).unwrap_or(240);
                for (k, price) in prices.into_iter().enumerate() {
                    let known = if k == 0 { fcr } else { afrr };
                    let _ = capacity[k].insert(start, minutes, price, known);
                }
            }
        };
        add_capacity(&mut capacity, &day);
        for (start, price) in rows {
            // One version per interval in a fresh series: insertion cannot fail.
            let _ = prices.insert(start, mtu, price, publication);
        }
        // Earlier days, each with its own rules (hourly before the 15-minute go-live) and known
        // from its own publication: the history forecasts learn from, never ahead of the clock. A
        // file's history is the unbroken run of days before the replayed one; a day that is there
        // in part is refused. Days after the replayed one are never read.
        let wanted = match &scenario.market {
            MarketSource::Synthetic { history_days, .. } => *history_days,
            MarketSource::File { .. } => MAX_HISTORY_DAYS,
        };
        let mut history_days = 0;
        let mut date = day.date();
        while history_days < wanted {
            let Some(earlier) = date.previous_day() else {
                break;
            };
            date = earlier;
            let Ok(d) = BusinessDay::new(date) else { break };
            let (Ok((m, _)), Ok((lo, hi, _)), Ok((st, _)), Ok((published, _))) = (
                rules.da_mtu(date),
                rules.da_price_limits(date),
                rules.granularity("da.price-granularity", date),
                rules.gate("da.publication", date),
            ) else {
                break; // before the rules' validity: no history is invented
            };
            let Some(rows) = prices_of(&d, m, st, (lo, hi))? else {
                break;
            };
            add_ida1(&mut ida1, &d, &rows, m, st);
            add_capacity(&mut capacity, &d);
            for (start, price) in rows {
                let _ = prices.insert(start, m, price, published);
            }
            history_days += 1;
        }
        let mut events = vec![
            Event {
                at: publication,
                kind: EventKind::Published("da.prices".into()),
            },
            Event {
                at: day.start(),
                kind: EventKind::DayStarted,
            },
            Event {
                at: day.end(),
                kind: EventKind::DayEnded,
            },
        ];
        if let Some(at) = ida1_publication.filter(|_| !ida1.is_empty()) {
            events.push(Event {
                at,
                kind: EventKind::Published("ida1.prices".into()),
            });
        }
        if !capacity[0].is_empty() {
            for (rule, what) in [
                ("fcr.publication", "fcr.results"),
                ("afrr.publication", "afrr.results"),
            ] {
                if let Ok((at, _)) = rules.gate(rule, day.date()) {
                    events.push(Event {
                        at,
                        kind: EventKind::Published(what.into()),
                    });
                }
            }
        }
        for gate in [
            "fcr.gate",
            "afrr.gate",
            "da.gate",
            "ida1.gate",
            "ida2.gate",
            "ida3.gate",
        ] {
            if let Ok((at, _)) = rules.gate(gate, day.date()) {
                events.push(Event {
                    at,
                    kind: EventKind::GateClosed(gate.into()),
                });
            }
        }
        let clock = Clock::new(scenario.start, scenario.end, events);
        Ok(Self {
            scenario,
            rules,
            clock,
            prices,
            ida1,
            capacity,
            history_days,
            day,
            mtu,
            publication,
            ida1_publication,
        })
    }

    /// The scenario.
    #[must_use]
    pub const fn scenario(&self) -> &Scenario {
        &self.scenario
    }

    /// The rules.
    #[must_use]
    pub const fn rules(&self) -> &RuleBook {
        &self.rules
    }

    /// The clock.
    #[must_use]
    pub const fn clock(&self) -> &Clock {
        &self.clock
    }

    /// The clock, to move it.
    pub const fn clock_mut(&mut self) -> &mut Clock {
        &mut self.clock
    }

    /// The bitemporal day-ahead prices: the replayed day and its history.
    #[must_use]
    pub const fn series(&self) -> &Series {
        &self.prices
    }

    /// The bitemporal IDA1 results: the replayed day and its history; empty for a data file (030).
    #[must_use]
    pub const fn ida1_series(&self) -> &Series {
        &self.ida1
    }

    /// The bitemporal balancing capacity clearing prices, FCR, aFRR⁺, aFRR⁻, one per 4-hour block
    /// (€/MW for the block): the replayed day and its history; empty for a data file (031).
    #[must_use]
    pub const fn capacity_series(&self) -> &[Series; 3] {
        &self.capacity
    }

    /// When the IDA1 results of the replayed day are published, if the rules say.
    #[must_use]
    pub const fn ida1_publication(&self) -> Option<OffsetDateTime> {
        self.ida1_publication
    }

    /// The delivery day replayed.
    #[must_use]
    pub const fn business_day(&self) -> &BusinessDay {
        &self.day
    }

    /// How many days before the replayed one have prices, without a gap: what forecasts learn from.
    #[must_use]
    pub const fn history_days(&self) -> u16 {
        self.history_days
    }

    /// A view of the market data at the clock's instant.
    #[must_use]
    pub fn view(&self) -> View<'_> {
        self.prices.at(self.clock.now())
    }

    /// When the day-ahead prices are published.
    #[must_use]
    pub const fn publication(&self) -> OffsetDateTime {
        self.publication
    }

    /// The day-ahead result as known now, or `None` before publication.
    #[must_use]
    pub fn day_ahead(&self) -> Option<DayAhead<'_>> {
        let prices = self.view().range(self.day.start(), self.day.end());
        if prices.is_empty() {
            return None;
        }
        let mtu_rule = self.rules.da_mtu(self.day.date()).ok()?.1;
        Some(DayAhead {
            day: self.day.date(),
            mtu_minutes: self.mtu,
            mtu_rule,
            known_at: self.publication,
            prices,
        })
    }

    /// Runs to the end and returns a deterministic summary.
    #[must_use]
    pub fn run_to_end(mut self) -> String {
        let mut out = String::new();
        let s = &self.scenario;
        let mtu_entry = self.rules.da_mtu(self.day.date()).map(|(_, e)| e.clone());
        let _ = writeln!(out, "scenario  {}\nday       {}", s.name, s.day);
        if let Ok(e) = &mtu_entry {
            let status = self
                .rules
                .source_of(e)
                .map_or("?".to_owned(), |src| src.status.to_string());
            let _ = writeln!(
                out,
                "mtu       {} min  (rule {} from {}, source {} [{status}])",
                self.mtu, e.id, e.valid_from, e.source
            );
        }
        let _ = writeln!(out, "start     {}\nevents", berlin(self.clock.now()));
        while !self.clock.finished() {
            for e in self.clock.advance_next() {
                let what = match &e.kind {
                    EventKind::GateClosed(id) => format!("gate closed  {id}"),
                    EventKind::Published(id) => format!("published    {id}"),
                    EventKind::DayStarted => "day started".to_owned(),
                    EventKind::DayEnded => "day ended".to_owned(),
                };
                let _ = writeln!(out, "  {}  {what}", berlin(e.at));
            }
        }
        if let Some(da) = self.day_ahead() {
            let values: Vec<Decimal> = da.prices.iter().map(|o| o.value.value()).collect();
            let n = Decimal::from(values.len());
            let min = values.iter().min().copied().unwrap_or_default();
            let max = values.iter().max().copied().unwrap_or_default();
            let mean = values
                .iter()
                .sum::<Decimal>()
                .checked_div(n)
                .unwrap_or_default()
                .round_dp(2);
            let negative = values
                .iter()
                .filter(|v| v.is_sign_negative() && !v.is_zero())
                .count();
            let _ = writeln!(
                out,
                "prices    {} intervals  min {}  mean {}  max {}  negative {}",
                values.len(),
                EurPerMwh::new(min),
                EurPerMwh::new(mean),
                EurPerMwh::new(max),
                negative
            );
        }
        let _ = writeln!(out, "end       {}", berlin(self.clock.now()));
        out
    }
}
