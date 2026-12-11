//! The intraday auctions on paper (030, 045): once the auction before has its results, each pool's
//! position is re-planned against scenarios of the next one; a person releases the change through
//! the same checks and journal; after its results every reader of the position — Fahrplan,
//! nomination, dispatch, delivery, positions — sees it. The three auctions are one path: a position,
//! an auction, a change.

use super::*;
use crate::plan::{IdaPlanned, IdaPool, Position};
use flexpool_plan::{Order, Session, apply, execute_change};

/// The results of a day's intraday auctions, by [`Ida::index`], one price per traded unit.
pub(super) type IdaPrices = [Option<Vec<f64>>; 3];

/// The change released for a day in an intraday auction.
#[derive(Debug, Clone)]
pub(super) struct IdaRelease {
    pub at: i64,
    pub by: String,
    pub digest: String,
    /// The first unit of the day it trades.
    pub first: usize,
    /// The orders per pool, in the day-ahead release's pool order.
    pub orders: Vec<Vec<Order>>,
    pub summary: Summary,
    pub withdrawn: Option<(i64, String)>,
}

/// An auction's re-plan, or why there is none.
type IdaPlan = Result<Arc<IdaPlanned>, String>;
/// The re-plans of a day per auction; `None` before the auction before it has its results.
pub(super) type IdaPlans = [Option<IdaPlan>; 3];
/// The re-plans computed per day and auction, with the fingerprint of the position they start from.
pub(super) type IdaCache = Mutex<BTreeMap<(Date, Ida), (String, IdaPlan)>>;

/// SHA-256 over the position a re-plan starts from: `pool|start|net MW` lines, to the watt. Fills
/// cut by a full or empty storage are no round numbers; a watt is far below any order.
fn base_digest(positions: &[Position], starts: &[OffsetDateTime]) -> String {
    let mut h = Sha256::new();
    for (pool, _, _, net, _) in positions {
        for (start, mw) in starts.iter().zip(net) {
            // Adding 0 turns a rounded -0 into 0.
            let mw = (mw * 1e6).round() / 1e6 + 0.0;
            h.update(format!("{pool}|{}|{mw:.6}\n", rfc3339(*start)).as_bytes());
        }
    }
    hex(&h.finalize())
}

/// SHA-256 over an intraday change: `pool|start|side|mw|limit` lines, as the day-ahead digest.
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

/// The journal kind of an auction's release.
const fn kind_of(auction: Ida) -> Kind {
    match auction {
        Ida::First => Kind::ReleasedIda1,
        Ida::Second => Kind::ReleasedIda2,
        Ida::Third => Kind::ReleasedIda3,
    }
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
            let mut net = vec![0.0; starts.len()];
            apply(&mut net, starts, &p.plan.orders, &fills);
            net
        })
        .collect()
}

/// What the re-plan starts from: each pool's storage, reserve and `net` position.
fn positions(pools: &[PlannedPool], net: Vec<Vec<f64>>) -> Vec<Position> {
    pools
        .iter()
        .zip(net)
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

fn problem(e: Problem) -> String {
    match e {
        Problem::NotFound(e) => e,
        Problem::Plan(e) => e.to_string(),
    }
}

/// What an intraday release record says it was decided with: risk and the gain threshold.
fn recorded(f: &BTreeMap<&str, &str>) -> Option<(flexpool_plan::Risk, u32)> {
    let risk = flexpool_plan::Risk::parse(f.get("risk").copied().unwrap_or_default())?;
    let min_gain = f.get("min_gain")?.parse().ok()?;
    Some((risk, min_gain))
}

impl Book {
    /// Walks the day's auctions in order from the day-ahead fills, up to but without `until`: every
    /// released, not withdrawn change fills at its auction's results, once known. Returns the net MW
    /// per pool and unit, sell positive, and per pool what each auction traded.
    fn walk(
        r: &Release,
        prices: &[f64],
        ida: &IdaPrices,
        until: Option<Ida>,
    ) -> (Vec<Vec<f64>>, Vec<Vec<AuctionView>>) {
        let mut net = da_net(&r.pools, &r.starts, r.hours, prices);
        let mut traded = vec![Vec::new(); r.pools.len()];
        for auction in Ida::ALL.into_iter().take_while(|a| Some(*a) != until) {
            let released = r.ida[auction.index()]
                .as_ref()
                .filter(|i| i.withdrawn.is_none());
            let Some((release, cleared)) = released.zip(ida[auction.index()].as_ref()) else {
                continue;
            };
            let session = Session {
                starts: &r.starts,
                hours: r.hours,
                first: release.first,
            };
            for (((p, position), orders), traded) in r
                .pools
                .iter()
                .zip(&mut net)
                .zip(&release.orders)
                .zip(&mut traded)
            {
                let (fills, pnl) = execute_change(position, orders, &session, cleared, &p.storage);
                let (mut bought, mut sold, mut filled) = (0.0, 0.0, 0);
                for (f, o) in fills.iter().zip(orders) {
                    filled += usize::from(f.filled);
                    match o.side {
                        Side::Buy => bought += f.mw * r.hours,
                        Side::Sell => sold += f.mw * r.hours,
                    }
                }
                traded.push(AuctionView {
                    auction: auction.name(),
                    bought_mwh: r2(bought),
                    sold_mwh: r2(sold),
                    pnl: r2(pnl),
                    filled,
                    orders: orders.len(),
                });
                apply(position, &r.starts, orders, &fills);
            }
        }
        (net, traded)
    }

    /// Net MW per pool and unit, sell positive: the day-ahead fills plus those of every intraday
    /// auction whose results are in `ida` (030 FR-006, 045 FR-004).
    pub(super) fn net_mw(r: &Release, prices: &[f64], ida: &IdaPrices) -> Vec<Vec<f64>> {
        Self::walk(r, prices, ida, None).0
    }

    /// Per pool what each intraday auction traded, once its results are known.
    pub(super) fn ida_auctions(
        r: &Release,
        prices: &[f64],
        ida: &IdaPrices,
    ) -> Vec<Vec<AuctionView>> {
        Self::walk(r, prices, ida, None).1
    }

    /// The results of `day`'s intraday auctions known at `at`.
    pub(super) fn ida_prices(&self, day: Date, at: OffsetDateTime) -> IdaPrices {
        Ida::ALL.map(|a| self.plans.forecasts().intraday_published(day, a, at))
    }

    /// Whether the results of `auction` were due by `at` and there are none.
    fn cancelled(&self, day: Date, auction: Ida, at: OffsetDateTime) -> bool {
        let f = self.plans.forecasts();
        f.offers(auction)
            && f.rules()
                .ida(auction, day)
                .is_ok_and(|t| at >= t.results && f.intraday_published(day, auction, at).is_none())
    }

    /// The position `auction` is re-planned from — what the auctions before it left, as known when
    /// the last of them had its results — and its fingerprint (045-intraday-auctions/SR-001).
    fn base(
        &self,
        day: Date,
        auction: Ida,
        r: &Release,
    ) -> Result<(Vec<Position>, String), String> {
        let f = self.plans.forecasts();
        let decided = f
            .rules()
            .ida(auction, day)
            .map_err(|e| e.to_string())?
            .decided;
        let prices = f
            .published(day, decided)
            .ok_or("the day-ahead prices are not known")?;
        let (net, _) = Self::walk(r, &prices, &self.ida_prices(day, decided), Some(auction));
        let positions = positions(&r.pools, net);
        let digest = base_digest(&positions, &r.starts);
        Ok((positions, digest))
    }

    /// The re-plans of the day's current day-ahead release, each once the auction before it has its
    /// results; computed once per position they start from. `None` while there is nothing to
    /// re-plan.
    pub(super) async fn ida_plans(&self, day: Date) -> IdaPlans {
        let mut plans = [const { None }; 3];
        for auction in Ida::ALL {
            plans[auction.index()] = self.ida_plan(day, auction).await;
        }
        plans
    }

    async fn ida_plan(&self, day: Date, auction: Ida) -> Option<IdaPlan> {
        let f = self.plans.forecasts();
        let now = f.now();
        let r = lock(&self.releases)
            .get(&day)
            .cloned()
            .filter(|r| r.withdrawn.is_none())?;
        f.published(day, now)?;
        let times = f.rules().ida(auction, day).ok()?;
        if now < times.decided || !f.offers(auction) {
            return None;
        }
        let (positions, base) = match self.base(day, auction, &r) {
            Ok(b) => b,
            Err(e) => return Some(Err(e)),
        };
        if let Some((d, plan)) = lock(&self.ida_cache).get(&(day, auction))
            && *d == base
        {
            return Some(plan.clone());
        }
        let min_gain = self.plans.settings().ida_min_gain_eur;
        let plan = self
            .plans
            .intraday_now(day, auction, r.risk, positions, min_gain)
            .await
            .map(Arc::new)
            .map_err(problem);
        lock(&self.ida_cache).insert((day, auction), (base, plan.clone()));
        Some(plan)
    }

    /// The pre-trade checks of an intraday change, on the position after it and the day's purchases
    /// over every auction (030-intraday-auction/SR-002, 045-intraday-auctions/SR-003).
    pub(super) fn ida_checks(&self, r: &Release, p: &IdaPlanned) -> Vec<CheckView> {
        let settings = self.plans.settings();
        let now = self.plans.forecasts().now();
        let auction = &p.auction;
        let label = auction.auction.label();
        let change = ida_summary(&p.pools, auction.hours);
        // What the other auctions of the day may have bought; a cancelled one bought nothing.
        let before: f64 = Ida::ALL
            .into_iter()
            .filter(|a| *a != auction.auction && !self.cancelled(p.day, *a, now))
            .filter_map(|a| r.ida[a.index()].as_ref())
            .filter(|i| i.withdrawn.is_none())
            .map(|i| i.summary.buy_eur)
            .sum();
        let (mut largest, mut over) = (0.0_f64, None);
        let (mut outside, mut off_unit) = (0usize, 0usize);
        for (pool, rated) in p.pools.iter().zip(r.pools.iter().map(|x| x.rated_mw)) {
            let cap = match settings.max_order_mw {
                0 => rated,
                m => rated.min(f64::from(m)),
            };
            for (t, start) in auction.starts.iter().enumerate() {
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
                outside += usize::from(!(auction.market.lo..=auction.market.hi).contains(&limit));
                // Only the units this auction trades (045-intraday-auctions/SR-002).
                let traded = auction.starts[auction.first..].contains(&o.start);
                off_unit += usize::from(o.mw <= Decimal::ZERO || !traded);
            }
        }
        let max_buy = settings.max_day_buy_eur;
        #[expect(clippy::cast_precision_loss, reason = "a limit of at most 1e8")]
        let max_buy_f = max_buy as f64;
        let buy = r.summary.buy_eur + before + change.buy_eur;
        let halt = self.alarms.halt();
        #[expect(clippy::cast_precision_loss, reason = "counts of orders")]
        let (outside_f, off_unit_f) = (outside as f64, off_unit as f64);
        vec![
            CheckView {
                id: "order-size",
                passed: over.is_none(),
                value: r2(largest),
                limit: (settings.max_order_mw > 0).then_some(f64::from(settings.max_order_mw)),
                detail: over
                    .map(|p| format!("the position after {label} exceeds the limit in {p}")),
            },
            CheckView {
                id: "day-buy",
                passed: max_buy == 0 || buy <= max_buy_f,
                value: r2(buy),
                limit: (max_buy > 0).then_some(max_buy_f),
                detail: Some("every auction of the day together".into()),
            },
            CheckView {
                id: "price-limits",
                value: outside_f,
                passed: outside == 0,
                limit: Some(0.0),
                detail: Some(format!(
                    "{} … {} EUR/MWh",
                    auction.market.lo, auction.market.hi
                )),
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
                passed: now < auction.times.gate,
                #[expect(clippy::cast_precision_loss, reason = "seconds of a day")]
                value: (auction.times.gate - now).whole_seconds() as f64,
                limit: Some(0.0),
                detail: Some(rfc3339(auction.times.gate)),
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

    /// Records the release of `plan` if it still starts from the day's position and every check
    /// passes — one critical section with the day-ahead release and the halt
    /// (030-intraday-auction/SR-002).
    pub(super) fn ida_release(&self, plan: &IdaPlanned, by: &str) -> Result<(), Rejection> {
        let mut releases = lock(&self.releases);
        let day = plan.day;
        let auction = plan.auction.auction;
        let label = auction.label();
        let Some(r) = releases.get(&day).filter(|r| r.withdrawn.is_none()) else {
            return Err(conflict(format!(
                "not released — {day} has no day-ahead release to correct"
            )));
        };
        if let Some(prev) = r.ida[auction.index()]
            .as_ref()
            .filter(|i| i.withdrawn.is_none())
        {
            return Err(conflict(format!(
                "not released — {label} for {day} is already released (sha256:{})",
                prev.digest
            )));
        }
        let (_, base) = self
            .base(day, auction, r)
            .map_err(|e| conflict(format!("not released — {e}")))?;
        let started: Vec<Position> = plan
            .pools
            .iter()
            .zip(&r.pools)
            .map(|(i, p)| {
                let (id, name) = (i.id.clone(), i.name.clone());
                (id, name, p.storage, i.position.clone(), None)
            })
            .collect();
        if base_digest(&started, &plan.auction.starts) != base {
            return Err(conflict(format!(
                "not released — the position of {day} changed since {label} was planned: look again"
            )));
        }
        let failing: Vec<String> = self
            .ida_checks(r, plan)
            .into_iter()
            .filter(|c| !c.passed)
            .map(|c| match (c.id, c.detail) {
                ("gate", Some(d)) => format!("gate: {label} closed at {d}"),
                ("day-buy", _) => format!(
                    "day-buy: {} (limit {}) every auction of the day together",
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
        let s = ida_summary(&plan.pools, plan.auction.hours);
        if s.orders == 0 {
            return Err(conflict(format!(
                "not released — no {label} orders: every pool keeps its position (expected gain below {} EUR)",
                plan.min_gain
            )));
        }
        let digest = ida_digest(&plan.pools);
        let text = format!(
            "day={day} auction={} risk={} issued={} min_gain={} da_digest=sha256:{} base=sha256:{base} rules=sha256:{} controls={} orders={} mwh={:.1} buy_eur={:.0} digest=sha256:{digest}",
            auction.name(),
            r.risk.name(),
            rfc3339(plan.auction.times.decided),
            plan.min_gain,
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
                    kind: kind_of(auction),
                    text,
                },
            )
            .map_err(|e| rejected(&e))?
            .ok_or_else(|| conflict("not released"))?;
        let release = IdaRelease {
            at: record.body.at,
            by: by.to_owned(),
            digest,
            first: plan.auction.first,
            orders: plan.pools.iter().map(|p| p.change.orders.clone()).collect(),
            summary: s,
            withdrawn: None,
        };
        if let Some(r) = releases.get_mut(&day) {
            r.ida[auction.index()] = Some(release);
            self.traded
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(day, Arc::new(r.clone()));
        }
        Ok(())
    }

    /// Withdraws every intraday release of `r` whose gate is open (the halt's critical section holds
    /// the lock); whether there was one.
    pub(super) fn withdraw_ida(
        &self,
        day: Date,
        r: &mut Release,
        at: i64,
        by: &str,
    ) -> Result<bool, Rejection> {
        let f = self.plans.forecasts();
        let now = f.now();
        let mut any = false;
        for auction in Ida::ALL {
            let open = f.rules().ida(auction, day).is_ok_and(|t| now < t.gate);
            let Some(ida) = r.ida[auction.index()]
                .as_mut()
                .filter(|i| open && i.withdrawn.is_none())
            else {
                continue;
            };
            // "<day> IDA1:" — never "<day>:", which withdraws the day-ahead release on restore.
            let text = format!(
                "{day} {}: {} orders withdrawn by the halt (sha256:{})",
                auction.label(),
                ida.summary.orders,
                ida.digest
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
            any = true;
        }
        Ok(any)
    }

    /// The intraday auctions of the day, in order (030 FR-009, 045 FR-010); none without rules.
    pub(super) fn ida_views(
        &self,
        day: Date,
        release: Option<&Release>,
        plans: IdaPlans,
    ) -> Vec<IdaView> {
        Ida::ALL
            .into_iter()
            .zip(plans)
            .filter_map(|(a, plan)| self.ida_view(day, a, release, plan))
            .collect()
    }

    fn ida_view(
        &self,
        day: Date,
        auction: Ida,
        release: Option<&Release>,
        plan: Option<IdaPlan>,
    ) -> Option<IdaView> {
        let f = self.plans.forecasts();
        let now = f.now();
        let times = f.rules().ida(auction, day).ok()?;
        let gate = times.gate;
        let unavailable = |reason: String| IdaView {
            auction: auction.name(),
            gate: rfc3339(gate),
            results: rfc3339(times.results),
            from: rfc3339(times.from),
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
        if !f.offers(auction) {
            return Some(unavailable(format!(
                "this scenario has no {} prices",
                auction.label()
            )));
        }
        let Some(r) = release.filter(|r| r.withdrawn.is_none()) else {
            return Some(unavailable("no day-ahead release to correct".into()));
        };
        let published = f.intraday_published(day, auction, now).is_some();
        let cancelled = self.cancelled(day, auction, now);
        let released = r.ida[auction.index()].as_ref();
        let release_view = released.map(|i| IdaReleaseView {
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
            state: if cancelled {
                IdaState::Cancelled
            } else if closed {
                IdaState::Closed
            } else {
                IdaState::Waiting
            },
            reason: None,
            release: release_view,
            published,
            ..unavailable(String::new())
        };
        let plan = match plan {
            None => return Some(base),
            Some(Err(_)) if cancelled => return Some(base),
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
            state: if closed { base.state } else { IdaState::Open },
            issued_at: Some(rfc3339(plan.auction.times.decided)),
            min_gain_eur: plan.min_gain,
            can_release: !closed
                && orders > 0
                && released.is_none_or(|i| i.withdrawn.is_some())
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
                        .map(|o| o.mw.to_f64().unwrap_or(0.0) * plan.auction.hours)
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

    /// The latest record of `auction`'s release of `day` that names every one of `fields`.
    fn ida_record(
        &self,
        day: Date,
        auction: Ida,
        fields: &[String],
    ) -> Option<flexpool_alarms::Record> {
        let day = format!("day={day}");
        self.alarms
            .records_of(kind_of(auction))
            .into_iter()
            .rfind(|r| {
                r.body.text.as_deref().is_some_and(|t| {
                    let held: Vec<&str> = t.split_whitespace().collect();
                    held.contains(&day.as_str())
                        && fields.iter().all(|f| held.contains(&f.as_str()))
                })
            })
    }

    /// Whether a halt after record `seq` withdrew the release of `auction`: by name, or with the
    /// day-ahead release it corrected.
    fn withdrawn_since(&self, day: Date, auction: Ida, seq: u64) -> bool {
        let (own, all) = (format!("{day} {}:", auction.label()), format!("{day}:"));
        self.alarms.records_of(Kind::Withdrawn).iter().any(|w| {
            w.seq > seq
                && w.body
                    .text
                    .as_deref()
                    .is_some_and(|t| t.starts_with(&own) || t.starts_with(&all))
        })
    }

    /// Restores the last release of each restored day's intraday auctions from the journal, in
    /// order: each recomputed from its record and the position the ones before it left, and checked
    /// against both fingerprints (D32, 030-intraday-auction/SR-003, 045-intraday-auctions/SR-001).
    pub(super) async fn restore_ida(&self) {
        let days: Vec<Date> = lock(&self.releases).keys().copied().collect();
        for (day, auction) in days
            .into_iter()
            .flat_map(|d| Ida::ALL.into_iter().map(move |a| (d, a)))
        {
            let Some(record) = self.ida_record(day, auction, &[]) else {
                continue;
            };
            if self.withdrawn_since(day, auction, record.seq) {
                continue;
            }
            let label = auction.label();
            let Some(r) = lock(&self.releases).get(&day).cloned() else {
                continue;
            };
            match self.rebuild_ida(day, auction, &r, &record).await {
                Ok(ida) => {
                    tracing::info!(%day, auction = label, orders = ida.summary.orders, "intraday release restored from the journal");
                    if let Some(r) = lock(&self.releases).get_mut(&day) {
                        r.ida[auction.index()] = Some(ida);
                        self.traded
                            .write()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(day, Arc::new(r.clone()));
                    }
                }
                Err(e) => {
                    tracing::error!(%day, auction = label, seq = record.seq, error = %e, "an intraday release in the journal cannot be restored: the day keeps the position before it");
                }
            }
        }
    }

    /// The release a record names, recomputed from it and from `r` as the auctions before left it.
    async fn rebuild_ida(
        &self,
        day: Date,
        auction: Ida,
        r: &Release,
        record: &flexpool_alarms::Record,
    ) -> Result<IdaRelease, String> {
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let names =
            |k: &str, digest: &str| f.get(k).copied() == Some(format!("sha256:{digest}").as_str());
        if !names("da_digest", &r.digest) {
            return Err("it corrects another day-ahead release".into());
        }
        let (risk, min_gain) = recorded(&f).ok_or("the record does not name every input")?;
        let (positions, base) = self.base(day, auction, r)?;
        if !names("base", &base) {
            return Err("it starts from another position".into());
        }
        let plan = self
            .plans
            .intraday_now(day, auction, risk, positions, min_gain)
            .await
            .map_err(problem)?;
        let digest = ida_digest(&plan.pools);
        if !names("digest", &digest) {
            return Err("the recomputed orders differ from the recorded ones".into());
        }
        Ok(IdaRelease {
            at: record.body.at,
            by: record.body.who.clone().unwrap_or_default(),
            digest,
            first: plan.auction.first,
            orders: plan.pools.iter().map(|p| p.change.orders.clone()).collect(),
            summary: ida_summary(&plan.pools, plan.auction.hours),
            withdrawn: None,
        })
    }

    /// *Recompute* for the intraday releases on top of the day-ahead release `r`, itself recomputed
    /// from its record: each from the position the recomputed ones before it left
    /// (030-intraday-auction/SR-003, 045-intraday-auctions/SR-001).
    pub(super) async fn replay_ida(&self, day: Date, mut r: Release) -> Vec<IdaReplayView> {
        let of = format!("da_digest=sha256:{}", r.digest);
        let mut out = Vec::new();
        for auction in Ida::ALL {
            let Some(record) = self.ida_record(day, auction, std::slice::from_ref(&of)) else {
                continue;
            };
            let recorded = fields(record.body.text.as_deref().unwrap_or_default())
                .get("digest")
                .map(|d| d.trim_start_matches("sha256:").to_owned())
                .unwrap_or_default();
            let (release, problem) = match self.rebuild_ida(day, auction, &r, &record).await {
                Ok(release) => (Some(release), None),
                Err(e) => (None, Some(e)),
            };
            out.push(IdaReplayView {
                auction: auction.name(),
                seq: record.seq,
                digest_recorded: recorded,
                identical: release.is_some(),
                problem,
            });
            // One withdrawn by a halt left no position behind.
            let withdrawn = self.withdrawn_since(day, auction, record.seq);
            r.ida[auction.index()] = release.filter(|_| !withdrawn);
        }
        out
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// Where an intraday auction stands for the day.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum IdaState {
    /// The auction before it has no results yet.
    Waiting,
    /// The re-plan is offered; the gate is open.
    Open,
    /// The gate has passed.
    Closed,
    /// The results were due and there are none: the auction did not take place, its orders are void.
    Cancelled,
    /// Nothing to trade for this day: `reason` says why.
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

/// One pool's change in an intraday auction.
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
    /// Gain of the re-plan over keeping the position before it.
    pub gain: GainView,
    /// The expected gain is below the threshold: the pool keeps its position.
    pub kept: bool,
}

/// An intraday release of a day.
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

/// An intraday auction of the day (030, 045).
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaView {
    /// `ida1`, `ida2` or `ida3`.
    pub auction: &'static str,
    /// Its gate (RFC 3339).
    pub gate: String,
    /// When its results are due.
    pub results: String,
    /// The start of the first unit it trades.
    pub from: String,
    /// Where it stands.
    pub state: IdaState,
    /// Why it is unavailable.
    pub reason: Option<String>,
    /// The re-plan's decision instant: the results of the auction before it.
    pub issued_at: Option<String>,
    /// The least expected gain per pool to trade, €.
    pub min_gain_eur: u32,
    /// The change per pool.
    pub pools: Vec<IdaPoolView>,
    /// The pre-trade checks on the position after it.
    pub checks: Vec<CheckView>,
    /// Every check passes, the gate is open and there are orders.
    pub can_release: bool,
    /// Its release.
    pub release: Option<IdaReleaseView>,
    /// Its results are known.
    pub published: bool,
}

/// One auction of a pool's position.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuctionView {
    /// `da`, `ida1`, `ida2` or `ida3`.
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

/// *Recompute* of an intraday release.
#[derive(Debug, Serialize, ToSchema)]
pub struct IdaReplayView {
    /// `ida1`, `ida2` or `ida3`.
    pub auction: &'static str,
    /// The record's sequence number.
    pub seq: u64,
    /// The change's fingerprint then.
    pub digest_recorded: String,
    /// Recomputed from the record and the position before it, the change is the same.
    pub identical: bool,
    /// What differs, or why it can no longer be recomputed.
    pub problem: Option<String>,
}

/// An intraday release.
#[derive(Debug, Deserialize, ToSchema)]
pub struct IdaReleaseRequest {
    /// `ida1`, `ida2` or `ida3`.
    pub auction: String,
    /// Delivery day (default: the replayed day).
    pub day: Option<String>,
}

/// Releases the change of a day's position in one intraday auction after every pre-trade check on
/// the position after it (030-intraday-auction/SR-002). A person's decision: no MCP tool
/// (030-intraday-auction/SR-001, 045-intraday-auctions/SR-004).
#[utoipa::path(post, path = "/api/v1/book/intraday/release", tag = "book", request_body = IdaReleaseRequest,
    responses((status = 200, description = "Released and journaled", body = BookView),
              (status = 400, description = "Unknown auction or a bad day", body = crate::ProblemSchema),
              (status = 404, description = "Nothing to trade in this auction", body = crate::ProblemSchema),
              (status = 409, description = "No day-ahead release, the auction before has no results yet, halted, gate passed or a check failed", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
pub(super) async fn release_intraday(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(req): Json<IdaReleaseRequest>,
) -> Response {
    let Some(auction) = Ida::parse(&req.auction) else {
        return ClientError::new(
            ErrorCode::InvalidRequest,
            format!("auction must be ida1, ida2 or ida3; got {:?}", req.auction),
        )
        .into_response();
    };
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
    if !b.plans.forecasts().offers(auction) {
        return ClientError::new(
            ErrorCode::NotFound,
            format!("this scenario has no {} prices", auction.label()),
        )
        .into_response();
    }
    let plan = match b.ida_plan(day, auction).await {
        Some(Ok(p)) => p,
        Some(Err(e)) => return ClientError::new(ErrorCode::NotFound, e).into_response(),
        None => {
            return *conflict(format!(
                "not released — {} for {day} needs a day-ahead release and the results of the auction before it",
                auction.label()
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
