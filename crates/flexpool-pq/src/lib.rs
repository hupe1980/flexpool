//! The prequalification operating test of the German TSOs (PQ conditions v1.05, 2024-07-05),
//! rehearsed: the combined double-peak [`programme`], a second-by-second [`respond`] of a group of
//! batteries, and its [`evaluate`]ion — periods, phase means, the prequalifiable power, the
//! allowed and acceptable bands and the 95 % rule, plus the storage the conditions ask for.
//!
//! Every number comes from the rule pack (`pq.toml`, `balancing.toml`) through [`Params`]. Pure:
//! time, seed, assets and faults are inputs; the same inputs give the same seconds to the watt.

mod evaluate;
mod programme;
mod response;

pub use evaluate::{
    Counts, DirectionResult, Evaluation, Failure, Period, PhaseCheck, PhaseResult, StorageCheck,
    evaluate,
};
pub use programme::{Phase, PhaseKind, programme};
pub use response::{Battery, Seconds, respond};

use flexpool_rules::{Missing, RuleBook};
use rust_decimal::prelude::ToPrimitive;
use serde::Serialize;
use time::Date;

/// The balancing product a rehearsal tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Product {
    /// Frequency containment reserve: the setpoint follows a frequency deviation.
    Fcr,
    /// Automatic frequency restoration reserve: the setpoint is sent.
    Afrr,
}

impl Product {
    /// Parses `fcr` or `afrr`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fcr" => Some(Self::Fcr),
            "afrr" => Some(Self::Afrr),
            _ => None,
        }
    }

    /// `fcr` or `afrr`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Fcr => "fcr",
            Self::Afrr => "afrr",
        }
    }
}

/// The test's numbers on a day, from the rule packs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Length of every phase, s (`pq.phase`).
    pub phase_s: i64,
    /// FCR: the longest power change period, s (`pq.fcr.power-change`).
    pub fcr_power_change_s: i64,
    /// FCR: the transient period ends this long after the setpoint change, s (`pq.fcr.transient`).
    pub fcr_transient_s: i64,
    /// FCR: the full-activation frequency deviation, Hz (`pq.fcr.deviation`).
    pub fcr_deviation_hz: f64,
    /// aFRR: the longest reaction time, s (`pq.afrr.reaction`).
    pub afrr_reaction_s: i64,
    /// aFRR: the power change period, s (`pq.afrr.power-change`).
    pub afrr_power_change_s: i64,
    /// FCR transient period: allowed and acceptable band, shares of the prequalifiable power.
    pub fcr_transient: (f64, f64),
    /// FCR stationary period: allowed and acceptable band.
    pub fcr_stationary: (f64, f64),
    /// FCR power change period: the largest over-fulfilment.
    pub fcr_over_fulfilment: f64,
    /// aFRR: allowed and acceptable band.
    pub afrr: (f64, f64),
    /// The least share of values in the allowed band (`pq.allowed-share`).
    pub allowed_share: f64,
    /// FCR: the largest share of a battery's rated power (`fcr.battery-share`, eq. 3.9).
    pub fcr_power_share: f64,
    /// FCR: usable energy per symmetric kW, s (`pq.fcr.energy`).
    pub fcr_energy_s: f64,
    /// aFRR: energy per kW of marketable power and direction, s (`afrr.endurance`).
    pub afrr_energy_s: f64,
    /// aFRR: energy per kW of prequalifiable power and direction, s (`pq.afrr.pq-energy`).
    pub afrr_pq_energy_s: f64,
}

impl Params {
    /// The numbers in force on `day`.
    ///
    /// # Errors
    /// [`Missing`] naming the first rule without an entry for `day`.
    pub fn from_rules(book: &RuleBook, day: Date) -> Result<Self, Missing> {
        let secs = |r: &str| book.seconds(r, day).map(|(s, _)| i64::from(s));
        let share = |r: &str| {
            book.share(r, day)
                .map(|(d, _)| d.to_f64().unwrap_or_default())
        };
        Ok(Self {
            phase_s: secs("pq.phase")?,
            fcr_power_change_s: secs("pq.fcr.power-change")?,
            fcr_transient_s: secs("pq.fcr.transient")?,
            fcr_deviation_hz: share("pq.fcr.deviation")?,
            afrr_reaction_s: secs("pq.afrr.reaction")?,
            afrr_power_change_s: secs("pq.afrr.power-change")?,
            fcr_transient: (
                share("pq.fcr.transient-allowed")?,
                share("pq.fcr.transient-acceptable")?,
            ),
            fcr_stationary: (
                share("pq.fcr.stationary-allowed")?,
                share("pq.fcr.stationary-acceptable")?,
            ),
            fcr_over_fulfilment: share("pq.fcr.over-fulfilment")?,
            afrr: (share("pq.afrr.allowed")?, share("pq.afrr.acceptable")?),
            allowed_share: share("pq.allowed-share")?,
            fcr_power_share: share("fcr.battery-share")?,
            fcr_energy_s: secs("pq.fcr.energy")? as f64,
            afrr_energy_s: secs("afrr.endurance")? as f64,
            afrr_pq_energy_s: secs("pq.afrr.pq-energy")? as f64,
        })
    }
}
