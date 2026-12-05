//! The first intraday auction on paper (030): once the day-ahead prices are published, each pool's
//! day-ahead position is re-planned against IDA1 scenarios; a person releases the change through
//! the same checks and journal; after the IDA1 results every reader of the position — Fahrplan,
//! nomination, dispatch, delivery, positions — sees day-ahead plus IDA1 fills.

use super::*;
use crate::plan::{IdaPlanned, IdaPool, Position};
use flexpool_plan::{Order, execute_change};

/// The IDA1 change released for a day.
#[derive(Debug, Clone)]
pub(super) struct IdaRelease {
    pub at: i64,
    pub by: String,
    pub digest: String,
    /// The orders per pool, in the day-ahead release's pool order.
    pub orders: Vec<Vec<Order>>,
    pub summary: Summary,
    pub withdrawn: Option<(i64, String)>,
}

/// The IDA1 plans computed per day, keyed by the day-ahead digest they start from.
pub(super) type IdaCache = Mutex<BTreeMap<Date, (String, Result<Arc<IdaPlanned>, String>)>>;

/// SHA-256 over the IDA1 change: `pool|start|side|mw|limit` lines, as the day-ahead digest.
pub(super) fn ida_digest(pools: &[IdaPool]) -> String {
    let mut h = Sha256::new();
    for p in pools {
        for o in &p.change.orders {
            let side = if o.side == Side::Buy { "buy" } else { "sell" };
            h.update(
                format!(
                    "{}|{}|{side}|{}|{}\n",
                    p.id,
                    rfc3339(o.start),
                    o.mw,
                    o.limit
                )
                .as_bytes(),
            );
        }
    }
    hex(&h.finalize())
}

fn ida_summary(pools: &[IdaPool], hours: f64) -> Summary {
    let mut s = Summary::default();
    for o in pools.iter().flat_map(|p| &p.change.orders) {
        let mw = o.mw.to_f64().unwrap_or(0.0);
        s.orders += 1;
        s.mwh += mw * hours;
        if o.side == Side::Buy {
            s.buy_eur += mw * o.limit.to_f64().unwrap_or(0.0).max(0.0) * hours;
        }
    }
    s
}

/// A signed order volume, MW, sell positive.
fn signed(o: &Order) -> f64 {
    let mw = o.mw.to_f64().unwrap_or(0.0);
    if o.side == Side::Sell { mw } else { -mw }
}

/// The day-ahead filled position of `pools`, MW per unit, sell positive.
pub(super) fn da_net(
    pools: &[PlannedPool],
    starts: &[OffsetDateTime],
    hours: f64,
    prices: &[f64],
) -> Vec<Vec<f64>> {
    pools
        .iter()
        .map(|p| {
            let (fills, _) = execute(&p.plan.orders, starts, prices, &p.storage, hours);
            starts
                .iter()
                .map(|start| {
                    fills
                        .iter()
                        .zip(&p.plan.orders)
                        .find(|(f, _)| f.start == *start)
                        .map_or(
                            0.0,
                            |(f, o)| if o.side == Side::Sell { f.mw } else { -f.mw },
                        )
                })
                .collect()
        })
        .collect()
}

/// The positions the IDA1 re-plan starts from.
pub(super) fn positions(
    pools: &[PlannedPool],
    starts: &[OffsetDateTime],
    hours: f64,
    prices: &[f64],
) -> Vec<Position> {
    pools
        .iter()
        .zip(da_net(pools, starts, hours, prices))
        .map(|(p, net)| {
            (
                p.id.clone(),
                p.name.clone(),
                p.storage,
                net,
                p.reserve.clone(),
            )
        })
        .collect()
}

/// What the IDA1 release record says it was decided with: risk and the gain threshold.
fn recorded(f: &BTreeMap<&str, &str>) -> Option<(flexpool_plan::Risk, u32)> {
    let risk = flexpool_plan::Risk::parse(f.get("risk").copied().unwrap_or_default())?;
    let min_gain = f.get("min_gain")?.parse().ok()?;
    Some((risk, min_gain))
}

impl Book {
    /// The released, not withdrawn IDA1 change of `r` and its prices, if both are known.
    fn ida_fills<'a>(
        r: &'a Release,
        ida: Option<&'a [f64]>,
    ) -> Option<(&'a IdaRelease, &'a [f64])> {
        r.ida.as_ref().filter(|i| i.withdrawn.is_none()).zip(ida)
    }

    /// Net MW per pool and unit, sell positive: the day-ahead fills, plus the IDA1 fills once
    /// `ida` (the IDA1 results) is known (030 FR-006).
    pub(super) fn net_mw(r: &Release, prices: &[f64], ida: Option<&[f64]>) -> Vec<Vec<f64>> {
        let da = da_net(&r.pools, &r.starts, r.hours, prices);
        let Some((release, ida)) = Self::ida_fills(r, ida) else {
            return da;
        };
        r.pools
            .iter()
            .zip(da)
            .zip(&release.orders)
            .map(|((p, position), orders)| {
                let (fills, _) =
                    execute_change(&position, orders, &r.starts, ida, &p.storage, r.hours);
                r.starts
                    .iter()
                    .zip(&position)
                    .map(|(start, base)| {
                        base + fills
                            .iter()
                            .zip(orders)
                            .find(|(f, _)| f.start == *start)
                            .map_or(0.0, |(f, o)| f.mw * signed(o).signum())
                    })
                    .collect()
            })
            .collect()
    }

    /// The IDA1 results of `day` at `at`, if they are known.
    pub(super) fn ida_prices(&self, day: Date, at: OffsetDateTime) -> Option<Vec<f64>> {
        self.plans.forecasts().ida1_published(day, at)
    }

    /// The IDA1 auction per pool after its results: bought, sold, result and fills.
    pub(super) fn ida_auction(
        r: &Release,
        prices: &[f64],
        ida: Option<&[f64]>,
    ) -> Vec<Option<AuctionView>> {
        let Some((release, ida)) = Self::ida_fills(r, ida) else {
            return vec![None; r.pools.len()];
        };
        r.pools
            .iter()
            .zip(da_net(&r.pools, &r.starts, r.hours, prices))
            .zip(&release.orders)
            .map(|((p, position), orders)| {
                let (fills, pnl) =
                    execute_change(&position, orders, &r.starts, ida, &p.storage, r.hours);
                let (mut bought, mut sold, mut filled) = (0.0, 0.0, 0);
                for (f, o) in fills.iter().zip(orders) {
                    filled += usize::from(f.filled);
                    match o.side {
                        Side::Buy => bought += f.mw * r.hours,
                        Side::Sell => sold += f.mw * r.hours,
                    }
                }
                Some(AuctionView {
                    auction: "ida1",
                    bought_mwh: r2(bought),
                    sold_mwh: r2(sold),
                    pnl: r2(pnl),
                    filled,
                    orders: orders.len(),
                })
            })
            .collect()
    }

    /// The IDA1 re-plan of the day's current day-ahead release, once its prices are published;
    /// computed once per day-ahead digest. `None` when there is nothing to re-plan.
    pub(super) async fn ida_plan(&self, day: Date) -> Option<Result<Arc<IdaPlanned>, String>> {
        let f = self.plans.forecasts();
        let r = lock(&self.releases)
            .get(&day)
            .cloned()
            .filter(|r| r.withdrawn.is_none())?;
        let prices = f.published(day, f.now())?;
        if let Some((d, plan)) = lock(&self.ida_cache).get(&day)
            && *d == r.digest
        {
            return Some(plan.clone());
        }
        let positions = positions(&r.pools, &r.starts, r.hours, &prices);
        let plan = self
            .plans
            .ida1_now(
                day,
                r.risk,
                positions,
                self.plans.settings().ida_min_gain_eur,
            )
            .await
            .map(Arc::new)
            .map_err(|e| match e {
                Problem::NotFound(e) => e,
                Problem::Plan(e) => e.to_string(),
            });
        lock(&self.ida_cache).insert(day, (r.digest.clone(), plan.clone()));
        Some(plan)
    }

    /// The pre-trade checks of an IDA1 change, on the position after it (030-intraday-auction/SR-002).
    pub(super) fn ida_checks(&self, r: &Release, p: &IdaPlanned) -> Vec<CheckView> {
        let settings = self.plans.settings();
        let now = self.plans.forecasts().now();
        let ida = ida_summary(&p.pools, p.hours);
        let (mut largest, mut over) = (0.0_f64, None);
        let (mut outside, mut off_unit) = (0usize, 0usize);
        for (pool, rated) in p.pools.iter().zip(r.pools.iter().map(|x| x.rated_mw)) {
            let cap = match settings.max_order_mw {
                0 => rated,
                m => rated.min(f64::from(m)),
            };
            for (t, start) in p.starts.iter().enumerate() {
                let change = pool
                    .change
                    .orders
                    .iter()
                    .find(|o| o.start == *start)
                    .map_or(0.0, signed);
                let net = (pool.position.get(t).copied().unwrap_or(0.0) + change).abs();
                largest = largest.max(net);
                if net > cap + 1e-9 {
                    over = Some(pool.name.clone());
                }
            }
            for o in &pool.change.orders {
                let limit = o.limit.to_f64().unwrap_or(f64::NAN);
                outside += usize::from(!(p.market.lo..=p.market.hi).contains(&limit));
                off_unit += usize::from(o.mw <= Decimal::ZERO || !p.starts.contains(&o.start));
            }
        }
        let max_buy = settings.max_day_buy_eur;
        #[expect(clippy::cast_precision_loss, reason = "a limit of at most 1e8")]
        let max_buy_f = max_buy as f64;
        let buy = r.summary.buy_eur + ida.buy_eur;
        let halt = self.alarms.halt();
        #[expect(clippy::cast_precision_loss, reason = "counts of orders")]
        let (outside_f, off_unit_f) = (outside as f64, off_unit as f64);
        vec![
            CheckView {
                id: "order-size",
                passed: over.is_none(),
                value: r2(largest),
                limit: (settings.max_order_mw > 0).then_some(f64::from(settings.max_order_mw)),
                detail: over.map(|p| format!("the position after IDA1 exceeds the limit in {p}")),
            },
            CheckView {
                id: "day-buy",
                passed: max_buy == 0 || buy <= max_buy_f,
                value: r2(buy),
                limit: (max_buy > 0).then_some(max_buy_f),
                detail: Some("day-ahead and IDA1 together".into()),
            },
            CheckView {
                id: "price-limits",
                value: outside_f,
                passed: outside == 0,
                limit: Some(0.0),
                detail: Some(format!("{} … {} EUR/MWh", p.market.lo, p.market.hi)),
            },
            CheckView {
                id: "units",
                passed: off_unit == 0,
                value: off_unit_f,
                limit: Some(0.0),
                detail: None,
            },
            CheckView {
                id: "gate",
                passed: now < p.gate,
                #[expect(clippy::cast_precision_loss, reason = "seconds of a day")]
                value: (p.gate - now).whole_seconds() as f64,
                limit: Some(0.0),
                detail: Some(rfc3339(p.gate)),
            },
            CheckView {
                id: "halt",
                passed: halt.is_none(),
                value: if halt.is_some() { 1.0 } else { 0.0 },
                limit: Some(0.0),
                detail: halt.map(|h| format!("halted by {}: {}", h.by, h.reason)),
            },
        ]
    }

    /// Records the IDA1 release of `plan` if it still starts from the day's day-ahead release and
    /// every check passes — one critical section with the day-ahead release and the halt (030-intraday-auction/SR-002).
    pub(super) fn ida_release(&self, plan: &IdaPlanned, by: &str) -> Result<(), Rejection> {
        let mut releases = lock(&self.releases);
        let day = plan.day;
        let Some(r) = releases.get(&day).filter(|r| r.withdrawn.is_none()) else {
            return Err(conflict(format!(
                "not released — {day} has no day-ahead release to correct"
            )));
        };
        if let Some(prev) = r.ida.as_ref().filter(|i| i.withdrawn.is_none()) {
            return Err(conflict(format!(
                "not released — IDA1 for {day} is already released (sha256:{})",
                prev.digest
            )));
        }
        let failing: Vec<String> = self
            .ida_checks(r, plan)
            .into_iter()
            .filter(|c| !c.passed)
            .map(|c| match (c.id, c.detail) {
                ("gate", Some(d)) => format!("gate: IDA1 closed at {d}"),
                ("day-buy", _) => format!(
                    "day-buy: {} (limit {}) day-ahead and IDA1 together",
                    c.value,
                    c.limit.unwrap_or(0.0)
                ),
                (_, Some(d)) => format!("{}: {d}", c.id),
                (_, None) => format!("{}: {} (limit {})", c.id, c.value, c.limit.unwrap_or(0.0)),
            })
            .collect();
        if !failing.is_empty() {
            return Err(conflict(format!("not released — {}", failing.join("; "))));
        }
        let s = ida_summary(&plan.pools, plan.hours);
        if s.orders == 0 {
            return Err(conflict(format!(
                "not released — no IDA1 orders: every pool keeps its day-ahead position (expected gain below {} EUR)",
                plan.min_gain
            )));
        }
        let digest = ida_digest(&plan.pools);
        let st = self.plans.settings();
        let text = format!(
            "day={day} auction=ida1 risk={} issued={} min_gain={} da_digest=sha256:{} rules=sha256:{} controls={} orders={} mwh={:.1} buy_eur={:.0} digest=sha256:{digest}",
            r.risk.name(),
            rfc3339(plan.issued_at),
            st.ida_min_gain_eur,
            r.digest,
            rules_fingerprint(),
            self.controls(day).fingerprint,
            s.orders,
            s.mwh,
            s.buy_eur,
        );
        // Journal before effect (030-intraday-auction/SR-003).
        let record = self
            .alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::ReleasedIda1,
                    text,
                },
            )
            .map_err(|e| rejected(&e))?
            .ok_or_else(|| conflict("not released"))?;
        let release = IdaRelease {
            at: record.body.at,
            by: by.to_owned(),
            digest,
            orders: plan.pools.iter().map(|p| p.change.orders.clone()).collect(),
            summary: s,
            withdrawn: None,
        };
        if let Some(r) = releases.get_mut(&day) {
            r.ida = Some(release);
            self.traded
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(day, Arc::new(r.clone()));
        }
        Ok(())
    }

    /// Withdraws the open IDA1 release of `r` (the halt's critical section holds the lock).
    pub(super) fn withdraw_ida(
        &self,
        day: Date,
        r: &mut Release,
        at: i64,
        by: &str,
    ) -> Result<bool, Rejection> {
        let now = self.plans.forecasts().now();
        let open = self
            .plans
            .forecasts()
            .rules()
            .gate("ida1.gate", day)
            .is_ok_and(|(g, _)| now < g);
        let Some(ida) = r.ida.as_mut().filter(|i| open && i.withdrawn.is_none()) else {
            return Ok(false);
        };
        // "<day> IDA1:" — never "<day>:", which withdraws the day-ahead release on restore.
        let text = format!(
            "{day} IDA1: {} orders withdrawn by the halt (sha256:{})",
            ida.summary.orders, ida.digest
        );
        self.alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::Withdrawn,
                    text,
                },
            )
            .map_err(|e| rejected(&e))?;
        ida.withdrawn = Some((at, by.to_owned()));
        Ok(true)
    }

    /// The IDA1 card of the book (030 FR-009).
    pub(super) fn ida_view(
        &self,
        day: Date,
        release: Option<&Release>,
        plan: Option<Result<Arc<IdaPlanned>, String>>,
    ) -> Option<IdaView> {
        let f = self.plans.forecasts();
        let now = f.now();
        let (gate, _) = f.rules().gate("ida1.gate", day).ok()?;
        let unavailable = |reason: String| IdaView {
            gate: rfc3339(gate),
            state: IdaState::Unavailable,
            reason: Some(reason),
            issued_at: None,
            min_gain_eur: self.plans.settings().ida_min_gain_eur,
            pools: Vec::new(),
            checks: Vec::new(),
            can_release: false,
            release: None,
            published: false,
        };
        if !f.has_ida1() {
            return Some(unavailable("this scenario has no IDA1 prices".into()));
        }
        let Some(r) = release.filter(|r| r.withdrawn.is_none()) else {
            return Some(unavailable("no day-ahead release to correct".into()));
        };
        let published = self.ida_prices(day, now).is_some();
        let release_view = r.ida.as_ref().map(|i| IdaReleaseView {
            at: unix(i.at),
            by: i.by.clone(),
            digest: i.digest.clone(),
            orders: i.summary.orders,
            mwh: r2(i.summary.mwh),
            buy_eur: r2(i.summary.buy_eur),
            withdrawn_at: i.withdrawn.as_ref().map(|w| unix(w.0)),
            withdrawn_by: i.withdrawn.as_ref().map(|w| w.1.clone()),
        });
        let closed = now >= gate;
        let base = IdaView {
            gate: rfc3339(gate),
            state: if closed {
                IdaState::Closed
            } else {
                IdaState::Waiting
            },
            reason: None,
            issued_at: None,
            min_gain_eur: self.plans.settings().ida_min_gain_eur,
            pools: Vec::new(),
            checks: Vec::new(),
            can_release: false,
            release: release_view,
            published,
        };
        let plan = match plan {
            None => return Some(base),
            Some(Err(e)) => {
                return Some(IdaView {
                    state: IdaState::Unavailable,
                    reason: Some(e),
                    ..base
                });
            }
            Some(Ok(p)) => p,
        };
        let checks = self.ida_checks(r, &plan);
        let orders = plan
            .pools
            .iter()
            .map(|p| p.change.orders.len())
            .sum::<usize>();
        Some(IdaView {
            state: if closed {
                IdaState::Closed
            } else {
                IdaState::Open
            },
            issued_at: Some(rfc3339(plan.issued_at)),
            min_gain_eur: plan.min_gain,
            can_release: !closed
                && orders > 0
                && r.ida.as_ref().is_none_or(|i| i.withdrawn.is_some())
                && checks.iter().all(|c| c.passed),
            pools: plan
                .pools
                .iter()
                .map(|p| IdaPoolView {
                    pool: p.id.clone(),
                    name: p.name.clone(),
                    orders: p.change.orders.len(),
                    mwh: r2(p
                        .change
                        .orders
                        .iter()
                        .map(|o| o.mw.to_f64().unwrap_or(0.0) * plan.hours)
                        .sum()),
                    gain: GainView {
                        expected: r2(p.change.gain.expected),
                        p10: r2(p.change.gain.p10),
                        p90: r2(p.change.gain.p90),
                    },
                    kept: p.change.kept,
                })
                .collect(),
            checks,
            ..base
        })
    }

    /// Restores the last IDA1 release of each restored day from the journal: recomputed from its
    /// record and checked against its digest (D32, 030-intraday-auction/SR-003).
    pub(super) async fn restore_ida(&self) {
        let withdrawn: Vec<(u64, String)> = self
            .alarms
            .records_of(Kind::Withdrawn)
            .into_iter()
            .map(|r| (r.seq, r.body.text.unwrap_or_default()))
            .collect();
        let days: Vec<Date> = lock(&self.releases).keys().copied().collect();
        for day in days {
            let wanted = format!("day={day}");
            let Some(record) = self
                .alarms
                .records_of(Kind::ReleasedIda1)
                .into_iter()
                .rfind(|r| {
                    r.body
                        .text
                        .as_deref()
                        .is_some_and(|t| t.split_whitespace().any(|f| f == wanted))
                })
            else {
                continue;
            };
            let tag = format!("{day} IDA1:");
            if withdrawn
                .iter()
                .any(|(seq, t)| *seq > record.seq && t.starts_with(&tag))
            {
                continue;
            }
            match self.rebuild_ida(day, &record).await {
                Ok(ida) => {
                    tracing::info!(%day, orders = ida.summary.orders, "IDA1 release restored from the journal");
                    if let Some(r) = lock(&self.releases).get_mut(&day) {
                        r.ida = Some(ida);
                        self.traded
                            .write()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(day, Arc::new(r.clone()));
                    }
                }
                Err(e) => {
                    tracing::error!(%day, seq = record.seq, error = %e, "an IDA1 release in the journal cannot be restored: the day keeps its day-ahead position");
                }
            }
        }
    }

    async fn rebuild_ida(
        &self,
        day: Date,
        record: &flexpool_alarms::Record,
    ) -> Result<IdaRelease, String> {
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let r = lock(&self.releases)
            .get(&day)
            .cloned()
            .ok_or("no day-ahead release")?;
        if f.get("da_digest").copied() != Some(format!("sha256:{}", r.digest).as_str()) {
            return Err("it corrects another day-ahead release".into());
        }
        let plan = self
            .replan_ida(day, &f, &r.pools, &r.starts, r.hours)
            .await?;
        let digest = ida_digest(&plan.pools);
        if f.get("digest").copied() != Some(format!("sha256:{digest}").as_str()) {
            return Err("the recomputed IDA1 orders differ from the recorded ones".into());
        }
        Ok(IdaRelease {
            at: record.body.at,
            by: record.body.who.clone().unwrap_or_default(),
            digest,
            orders: plan.pools.iter().map(|p| p.change.orders.clone()).collect(),
            summary: ida_summary(&plan.pools, plan.hours),
            withdrawn: None,
        })
    }

    /// The IDA1 plan a record was released with, from the record and the day-ahead position.
    async fn replan_ida(
        &self,
        day: Date,
        f: &BTreeMap<&str, &str>,
        pools: &[PlannedPool],
        starts: &[OffsetDateTime],
        hours: f64,
    ) -> Result<IdaPlanned, String> {
        let (risk, min_gain) = recorded(f).ok_or("the record does not name every input")?;
        let fc = self.plans.forecasts();
        let prices = fc
            .published(day, fc.now())
            .ok_or("the day-ahead prices are not known")?;
        self.plans
            .ida1_now(
                day,
                risk,
                positions(pools, starts, hours, &prices),
                min_gain,
            )
            .await
            .map_err(|e| match e {
                Problem::NotFound(e) => e,
                Problem::Plan(e) => e.to_string(),
            })
    }

    /// *Recompute* for the IDA1 release that corrects the day-ahead release `planned` recomputed
    /// from its record (030-intraday-auction/SR-003).
    pub(super) async fn replay_ida(
        &self,
        day: Date,
        planned: &Planned,
        da_digest: &str,
    ) -> Option<IdaReplayView> {
        let wanted = (
            format!("day={day}"),
            format!("da_digest=sha256:{da_digest}"),
        );
        let record = self
            .alarms
            .records_of(Kind::ReleasedIda1)
            .into_iter()
            .rfind(|r| {
                r.body.text.as_deref().is_some_and(|t| {
                    let mut fs = t.split_whitespace();
                    let all: Vec<&str> = fs.by_ref().collect();
                    all.contains(&wanted.0.as_str()) && all.contains(&wanted.1.as_str())
                })
            })?;
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let recorded = f
            .get("digest")
            .map(|d| d.trim_start_matches("sha256:").to_owned())
            .unwrap_or_default();
        let recomputed = self
            .replan_ida(day, &f, &planned.pools, &planned.starts, planned.hours)
            .await
            .ok()
            .map(|p| ida_digest(&p.pools));
        Some(IdaReplayView {
            seq: record.seq,
            identical: recomputed.as_deref() == Some(recorded.as_str()),
            digest_recorded: recorded,
            digest_recomputed: recomputed,
        })
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// Where IDA1 stands for the day.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum IdaState {
    /// The day-ahead results are not out yet.
    Waiting,
    /// The re-plan is offered; the gate is open.
    Open,
    /// The IDA1 gate has passed.
    Closed,
    /// No IDA1 for this day: `reason` says why.
    Unavailable,
}

/// A range of gains, €.
#[derive(Debug, Serialize, ToSchema)]
pub struct GainView {
    /// Mean over the scenarios.
    pub expected: f64,
    /// 10 % quantile.
    pub p10: f64,
    /// 90 % quantile.
    pub p90: f64,
}

/// One pool's IDA1 change.
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaPoolView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// Orders of the change.
    pub orders: usize,
    /// Energy of the change, MWh.
    pub mwh: f64,
    /// Gain of the re-plan over keeping the day-ahead position.
    pub gain: GainView,
    /// The expected gain is below the threshold: the pool keeps its position.
    pub kept: bool,
}

/// The IDA1 release of a day.
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaReleaseView {
    /// Released at.
    pub at: String,
    /// Released by.
    pub by: String,
    /// SHA-256 of the change.
    pub digest: String,
    /// Orders.
    pub orders: usize,
    /// Energy of the orders, MWh.
    pub mwh: f64,
    /// Worst-case purchase, €.
    pub buy_eur: f64,
    /// Withdrawn by a halt at.
    pub withdrawn_at: Option<String>,
    /// Withdrawn by.
    pub withdrawn_by: Option<String>,
}

/// The first intraday auction of the day (030).
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaView {
    /// The IDA1 gate (RFC 3339).
    pub gate: String,
    /// Where it stands.
    pub state: IdaState,
    /// Why IDA1 is unavailable.
    pub reason: Option<String>,
    /// The re-plan's decision instant: the day-ahead publication.
    pub issued_at: Option<String>,
    /// The least expected gain per pool to trade, €.
    pub min_gain_eur: u32,
    /// The change per pool.
    pub pools: Vec<IdaPoolView>,
    /// The pre-trade checks on the position after IDA1.
    pub checks: Vec<CheckView>,
    /// Every check passes, the gate is open and there are orders.
    pub can_release: bool,
    /// The IDA1 release.
    pub release: Option<IdaReleaseView>,
    /// The IDA1 results are known.
    pub published: bool,
}

/// One auction of a pool's position.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuctionView {
    /// `da` or `ida1`.
    pub auction: &'static str,
    /// MWh bought.
    pub bought_mwh: f64,
    /// MWh sold.
    pub sold_mwh: f64,
    /// Paper result, €.
    pub pnl: f64,
    /// Orders filled.
    pub filled: usize,
    /// Orders released.
    pub orders: usize,
}

/// *Recompute* of the IDA1 release.
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaReplayView {
    /// The record's sequence number.
    pub seq: u64,
    /// The change's fingerprint then.
    pub digest_recorded: String,
    /// Recomputed from the record and the day-ahead position, if it still can be.
    pub digest_recomputed: Option<String>,
    /// The change is the same.
    pub identical: bool,
}

/// An IDA1 release.
#[derive(Debug, Deserialize, ToSchema)]
pub struct IdaReleaseRequest {
    /// Delivery day (default: the replayed day).
    pub day: Option<String>,
}

/// Releases the IDA1 change of a day's day-ahead position after every pre-trade check on the
/// position after it (030-intraday-auction/SR-002). A person's decision: no MCP tool (030-intraday-auction/SR-001).
#[utoipa::path(post, path = "/api/v1/book/intraday/release", tag = "book", request_body = IdaReleaseRequest,
    responses((status = 200, description = "Released and journaled", body = BookView),
              (status = 404, description = "No IDA1 plan", body = crate::ProblemSchema),
              (status = 409, description = "No day-ahead release, halted, gate passed or a check failed", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
pub(super) async fn release_ida1(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(req): Json<IdaReleaseRequest>,
) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: req.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    let plan = match b.ida_plan(day).await {
        Some(Ok(p)) => p,
        Some(Err(e)) => return ClientError::new(ErrorCode::NotFound, e).into_response(),
        None => {
            return *conflict(format!(
                "not released — {day} has no published day-ahead release to correct"
            ));
        }
    };
    let by = who(identity);
    let b2 = Arc::clone(&b);
    let done = tokio::task::spawn_blocking(move || b2.ida_release(&plan, &by)).await;
    match done {
        Ok(Ok(())) => {
            let model = lock(&b.releases).get(&day).map(|r| r.model.clone());
            let risk = lock(&b.releases)
                .get(&day)
                .map(|r| r.risk.name().to_owned());
            get_book(
                State(b),
                Query(PlanParams {
                    day: Some(day.to_string()),
                    model,
                    risk,
                }),
            )
            .await
        }
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the release failed").into_response(),
    }
}
