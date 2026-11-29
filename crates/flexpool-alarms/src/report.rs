//! What the records say: the shift handover and the alarm KPIs (EEMUA 191 / ISA-18.2).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::engine::{Alarm, Definitions, Engine};
use crate::journal::{Kind, Record};

/// A shift handover generated from the records of `[from, to]`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Handover {
    /// Start, Unix seconds.
    pub from: i64,
    /// End, Unix seconds.
    pub to: i64,
    /// Alarms active now and not shelved, by priority.
    pub active: Vec<Alarm>,
    /// Alarms on the shelf, by return time.
    pub shelved: Vec<Alarm>,
    /// Raised in the period.
    pub raised: Vec<Record>,
    /// Cleared in the period.
    pub cleared: Vec<Record>,
    /// Notes in the period.
    pub notes: Vec<Record>,
    /// Trading events in the period: releases, withdrawals, halts and resumes (009).
    pub trading: Vec<Record>,
    /// The last acceptance in the period.
    pub accepted: Option<Record>,
    /// Raised per priority 1, 2, 3.
    pub raised_by_priority: [usize; 3],
}

/// The handover for `[from, to]`.
#[must_use]
pub fn handover(engine: &Engine, from: i64, to: i64) -> Handover {
    let mut active: Vec<Alarm> = engine
        .alarms()
        .filter(|a| a.shelved.is_none())
        .cloned()
        .collect();
    active.sort_by_key(|a| (a.priority, a.raised_at));
    let mut shelved: Vec<Alarm> = engine
        .alarms()
        .filter(|a| a.shelved.is_some())
        .cloned()
        .collect();
    shelved.sort_by_key(|a| a.shelved.as_ref().map(|s| s.until));
    let period: Vec<&Record> = engine
        .journal()
        .records()
        .filter(|r| (from..=to).contains(&r.body.at))
        .collect();
    let of = |k: Kind| -> Vec<Record> {
        period
            .iter()
            .filter(|r| r.kind() == Some(k))
            .map(|r| (*r).clone())
            .collect()
    };
    let raised = of(Kind::Raised);
    let mut raised_by_priority = [0; 3];
    for r in &raised {
        if let Some(p) = r.body.priority.filter(|p| (1..=3).contains(p)) {
            raised_by_priority[usize::from(p - 1)] += 1;
        }
    }
    Handover {
        from,
        to,
        active,
        shelved,
        cleared: of(Kind::Cleared),
        notes: of(Kind::Note),
        trading: period
            .iter()
            .filter(|r| r.kind().is_some_and(Kind::is_trading))
            .map(|r| (*r).clone())
            .collect(),
        accepted: of(Kind::HandoverAccepted).pop(),
        raised,
        raised_by_priority,
    }
}

/// One frequent alarm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TopAlarm {
    /// Alarm id.
    pub alarm: String,
    /// Raises in the last 24 hours.
    pub count: usize,
    /// Whether it chatters (raised again and again within the chattering window).
    pub chattering: bool,
}

/// The alarm system against its philosophy, over the last 24 hours.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Kpis {
    /// Raises per 10 minutes, averaged over 24 h.
    pub rate_per_10min: f64,
    /// The target (count per 10 minutes).
    pub target_per_10min: f64,
    /// The most raises in any 10 minutes.
    pub peak_10min: usize,
    /// Whether the peak was a flood.
    pub flood: bool,
    /// The flood threshold (count per 10 minutes).
    pub flood_threshold: u32,
    /// Alarms active longer than the standing limit.
    pub standing: usize,
    /// The five most frequent alarms.
    pub top: Vec<TopAlarm>,
}

/// The KPIs as of `now`.
#[must_use]
pub fn kpis(engine: &Engine, defs: &Definitions, now: i64) -> Kpis {
    let day = 86_400;
    let raises: Vec<(&str, i64)> = engine
        .journal()
        .records()
        .filter(|r| r.kind() == Some(Kind::Raised) && r.body.at > now - day && r.body.at <= now)
        .filter_map(|r| r.body.alarm.as_deref().map(|a| (a, r.body.at)))
        .collect();
    let window = i64::from(defs.flood.1);
    let mut times: Vec<i64> = raises.iter().map(|(_, t)| *t).collect();
    times.sort_unstable();
    let mut peak = 0;
    let mut start = 0;
    for end in 0..times.len() {
        while times[end] - times[start] >= window {
            start += 1;
        }
        peak = peak.max(end - start + 1);
    }
    let mut by_alarm: BTreeMap<&str, Vec<i64>> = BTreeMap::new();
    for (a, t) in &raises {
        by_alarm.entry(a).or_default().push(*t);
    }
    let (chatter_count, chatter_window) =
        (defs.chattering.0 as usize, i64::from(defs.chattering.1));
    let mut top: Vec<TopAlarm> = by_alarm
        .into_iter()
        .map(|(alarm, mut ts)| {
            ts.sort_unstable();
            let chattering = chatter_count > 0
                && ts
                    .windows(chatter_count)
                    .any(|w| w[w.len() - 1] - w[0] < chatter_window);
            TopAlarm {
                alarm: alarm.to_owned(),
                count: ts.len(),
                chattering,
            }
        })
        .collect();
    top.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.alarm.cmp(&b.alarm)));
    top.truncate(5);
    let per_10 = |(count, window): (u32, u32)| f64::from(count) * 600.0 / f64::from(window.max(1));
    #[expect(clippy::cast_precision_loss, reason = "counts of a day")]
    let rate_per_10min = raises.len() as f64 / 144.0;
    Kpis {
        rate_per_10min,
        target_per_10min: per_10(defs.target),
        peak_10min: peak,
        // ISA-18.2: a flood is *more than* the threshold in the window.
        flood: peak > defs.flood.0 as usize,
        flood_threshold: defs.flood.0,
        standing: engine
            .alarms()
            .filter(|a| {
                a.cleared_at.is_none()
                    && a.shelved.is_none()
                    && now - a.raised_at > i64::from(defs.standing)
            })
            .count(),
        top,
    }
}
