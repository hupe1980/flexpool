//! Balancing capacity bids on paper (031): FCR and aFRR for the next day, decided before the FCR
//! gate, released by a person through checks, journaled, withdrawn by a halt, awarded against the
//! simulated regelleistung.net results — and held by every later plan of the day.

use super::*;
use crate::plan::{BalancingPlanned, BalancingPool, Held};
use flexpool_plan::{AFRR_NEG, AFRR_POS, Bid, FCR};
use flexpool_rules::Pricing;

/// A product family: one gate, one results instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Family {
    Fcr,
    Afrr,
}

impl Family {
    const ALL: [Self; 2] = [Self::Fcr, Self::Afrr];

    const fn name(self) -> &'static str {
        match self {
            Self::Fcr => "fcr",
            Self::Afrr => "afrr",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.name() == s)
    }

    const fn of(product: usize) -> Self {
        if product == FCR {
            Self::Fcr
        } else {
            Self::Afrr
        }
    }

    const fn gate(self, plan: &BalancingPlanned) -> OffsetDateTime {
        match self {
            Self::Fcr => plan.fcr_gate,
            Self::Afrr => plan.afrr_gate,
        }
    }
}

const PRODUCTS: [&str; 3] = ["fcr", "afrr-pos", "afrr-neg"];

/// The balancing bids released for a day.
#[derive(Debug, Clone)]
pub(super) struct BalancingRelease {
    pub at: i64,
    pub by: String,
    pub digest: String,
    pub plan: Arc<BalancingPlanned>,
    /// The families released: those whose gate was open.
    pub families: Vec<Family>,
    /// Families withdrawn by a halt: when and by whom.
    pub withdrawn: Vec<(Family, i64, String)>,
}

impl BalancingRelease {
    fn active(&self, family: Family) -> bool {
        self.families.contains(&family) && !self.withdrawn.iter().any(|w| w.0 == family)
    }
}

/// The balancing plans per day, keyed by their decision instant, model and risk.
/// The blocks of a day (Unix seconds), the reserve held per pool and block, and the release's
/// time (033).
pub(crate) type HeldBlocks = (Vec<(i64, i64)>, Held, i64);

pub(super) type BalancingCache =
    Mutex<BTreeMap<Date, ((i64, String, String), Result<Arc<BalancingPlanned>, String>)>>;

/// SHA-256 over the bids of `families`: `pool|product|block start|mw|price|energy` lines.
fn balancing_digest(plan: &BalancingPlanned, families: &[Family]) -> String {
    let mut h = Sha256::new();
    for p in &plan.pools {
        for b in p
            .proposal
            .bids
            .iter()
            .filter(|b| families.contains(&Family::of(b.product)))
        {
            let start = plan
                .blocks
                .get(b.block)
                .map(|x| rfc3339(x.0))
                .unwrap_or_default();
            let energy = b
                .energy
                .map(|e| e.to_string())
                .unwrap_or_else(|| "-".into());
            h.update(
                format!(
                    "{}|{}|{start}|{}|{}|{energy}\n",
                    p.id, PRODUCTS[b.product], b.mw, b.price
                )
                .as_bytes(),
            );
        }
    }
    hex(&h.finalize())
}

fn mw(b: &Bid) -> f64 {
    b.mw.to_f64().unwrap_or(0.0)
}

fn price(b: &Bid) -> f64 {
    b.price.to_f64().unwrap_or(f64::MAX)
}

/// What a balancing record says it was decided with.
fn recorded(
    f: &BTreeMap<&str, &str>,
) -> Option<(
    String,
    flexpool_plan::Risk,
    OffsetDateTime,
    crate::plan::Settings,
    Vec<Family>,
)> {
    let get = |k: &str| f.get(k).copied().unwrap_or_default();
    let settings = crate::plan::Settings {
        round_trip_percent: get("round_trip").parse().ok()?,
        cycle_cost: get("cycle_cost").parse().ok()?,
        max_order_mw: get("max_order_mw").parse().ok()?,
        max_day_buy_eur: 0,
        ida_min_gain_eur: 0,
        reserve_n_minus_1: get("n1") == "true",
    };
    let risk = flexpool_plan::Risk::parse(get("risk"))?;
    let decided = OffsetDateTime::parse(get("decided"), &Rfc3339).ok()?;
    let families: Vec<Family> = get("families")
        .split(',')
        .filter_map(Family::parse)
        .collect();
    (!families.is_empty()).then(|| (get("model").to_owned(), risk, decided, settings, families))
}

impl Book {
    /// The balancing plan of `day` for `model` and `risk`, decided as of now or the FCR gate,
    /// whichever is earlier; `None` without balancing rules for the day.
    pub(super) async fn balancing_plan(
        &self,
        day: Date,
        model: &str,
        risk: flexpool_plan::Risk,
    ) -> Option<Result<Arc<BalancingPlanned>, String>> {
        let f = self.plans.forecasts();
        let (gate, _) = f.rules().gate("fcr.gate", day).ok()?;
        let at = f.now().min(gate);
        let key = (
            at.unix_timestamp(),
            model.to_owned(),
            risk.name().to_owned(),
        );
        if let Some((k, v)) = lock(&self.balancing_cache).get(&day)
            && *k == key
        {
            return Some(v.clone());
        }
        let planned = self
            .plans
            .balancing_now(day, model.to_owned(), risk, at, self.plans.settings())
            .await
            .map(Arc::new)
            .map_err(|e| match e {
                Problem::NotFound(e) => e,
                Problem::Plan(e) => e.to_string(),
            });
        lock(&self.balancing_cache).insert(day, (key, planned.clone()));
        Some(planned)
    }

    /// The clearing prices per product and block known now, and how each product pays.
    fn results(&self, day: Date) -> ([Option<Vec<f64>>; 3], [Pricing; 3]) {
        let f = self.plans.forecasts();
        let pricing = |rule: &str| {
            f.rules()
                .pricing(rule, day)
                .map_or(Pricing::PayAsBid, |(p, _)| p)
        };
        let afrr = pricing("afrr.pricing");
        (
            f.capacity_published(day, f.now()),
            [pricing("fcr.pricing"), afrr, afrr],
        )
    }

    /// The reserve the plans of `day` hold now: awarded once a product's results are known, the
    /// released bids before them; nothing withdrawn (031-balancing-bids/SR-003).
    pub(super) fn held(&self, day: Date) -> Held {
        let Some(r) = lock(&self.balancing).get(&day).cloned() else {
            return Held::new();
        };
        self.held_of(&r, day, false)
    }

    /// The reserve `r` holds; with `awarded_only`, only what results already awarded.
    fn held_of(&self, r: &BalancingRelease, day: Date, awarded_only: bool) -> Held {
        let (published, _) = self.results(day);
        let mut held = Held::new();
        for p in &r.plan.pools {
            let mut blocks = vec![[0.0; 3]; r.plan.blocks.len()];
            for b in p
                .proposal
                .bids
                .iter()
                .filter(|b| r.active(Family::of(b.product)))
            {
                let clearing = published[b.product].as_ref().and_then(|c| c.get(b.block));
                let won = if awarded_only {
                    clearing.is_some_and(|c| price(b) <= *c + 1e-9)
                } else {
                    clearing.is_none_or(|c| price(b) <= *c + 1e-9)
                };
                if won && let Some(slot) = blocks.get_mut(b.block) {
                    slot[b.product] = mw(b);
                }
            }
            held.insert(p.id.clone(), blocks);
        }
        held
    }

    /// The reserve awarded on `day` (results known, nothing withdrawn) with its blocks and the
    /// release's time — the real-time plane's awards (033).
    pub(crate) fn held_blocks(&self, day: Date) -> Option<HeldBlocks> {
        let r = lock(&self.balancing).get(&day).cloned()?;
        Some(self.held_blocks_of(&r, day))
    }

    /// [`Book::held_blocks`] without waiting: `None` while a release holds the lock — the alarm
    /// tick asks under the engine's lock, which a release takes while holding this one.
    pub(crate) fn try_held_blocks(&self, day: Date) -> Option<Option<HeldBlocks>> {
        let r = match self.balancing.try_lock() {
            Ok(g) => g.get(&day).cloned(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
            Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner().get(&day).cloned(),
        };
        Some(r.map(|r| self.held_blocks_of(&r, day)))
    }

    fn held_blocks_of(&self, r: &BalancingRelease, day: Date) -> HeldBlocks {
        let blocks = r
            .plan
            .blocks
            .iter()
            .map(|(s, e)| (s.unix_timestamp(), e.unix_timestamp()))
            .collect();
        (blocks, self.held_of(r, day, true), r.at)
    }

    /// The awarded capacity payment of `pool` on `day`, once any results are known.
    pub(super) fn capacity_eur(&self, day: Date, pool: &str) -> Option<f64> {
        let r = lock(&self.balancing).get(&day).cloned()?;
        let (published, pricing) = self.results(day);
        let p = r.plan.pools.iter().find(|p| p.id == pool)?;
        let mut any = false;
        let mut sum = 0.0;
        for b in p
            .proposal
            .bids
            .iter()
            .filter(|b| r.active(Family::of(b.product)))
        {
            if let Some(clearing) = published[b.product].as_ref().and_then(|c| c.get(b.block)) {
                any = true;
                if price(b) <= clearing + 1e-9 {
                    let paid = match pricing[b.product] {
                        Pricing::PayAsCleared => *clearing,
                        Pricing::PayAsBid => price(b),
                    };
                    sum += mw(b) * paid;
                }
            }
        }
        any.then(|| r2(sum))
    }

    fn balancing_checks(&self, plan: &BalancingPlanned) -> Vec<CheckView> {
        let settings = self.plans.settings();
        let now = self.plans.forecasts().now();
        let rules = self.plans.forecasts().rules();
        let share = rules
            .share("fcr.battery-share", plan.day)
            .map_or(0.8, |(s, _)| s.to_f64().unwrap_or(0.8));
        let (lo, hi) = rules
            .price_limits("afrr.energy-price-limits", plan.day)
            .map_or((-15_000.0, 15_000.0), |(lo, hi, _)| {
                (
                    lo.value().to_f64().unwrap_or(0.0),
                    hi.value().to_f64().unwrap_or(0.0),
                )
            });
        // The tightest block of any pool: (used − allowed, used, allowed).
        let tightest = |a: (f64, f64, f64), used: f64, allowed: f64| {
            if used - allowed > a.0 {
                (used - allowed, used, allowed)
            } else {
                a
            }
        };
        let (mut power, mut fcr) = ((f64::MIN, 0.0, 0.0), (f64::MIN, 0.0, 0.0));
        let (mut off_unit, mut outside, mut largest) = (0usize, 0usize, 0.0_f64);
        for p in &plan.pools {
            for h in &p.proposal.held {
                let used = (h[FCR] + h[AFRR_POS]).max(h[FCR] + h[AFRR_NEG]);
                power = tightest(power, used, p.direction_mw);
                fcr = tightest(fcr, h[FCR], share * p.group_mw);
            }
            for b in &p.proposal.bids {
                let v = mw(b);
                largest = largest.max(v);
                if v < 1.0 || v.fract() != 0.0 || b.block >= plan.blocks.len() {
                    off_unit += 1;
                }
                if b.energy
                    .and_then(|e| e.to_f64())
                    .is_some_and(|e| !(lo..=hi).contains(&e))
                {
                    outside += 1;
                }
            }
        }
        let max_mw = settings.max_order_mw;
        let halt = self.alarms.halt();
        #[expect(clippy::cast_precision_loss, reason = "counts of bids and blocks")]
        let count = |n: usize| n as f64;
        vec![
            CheckView {
                id: "reserve-power",
                passed: power.0 <= 1e-9,
                value: power.1,
                limit: Some(power.2),
                detail: settings.reserve_n_minus_1.then(|| "N-1".to_owned()),
            },
            CheckView {
                id: "fcr-share",
                passed: fcr.0 <= 1e-9,
                value: fcr.1,
                limit: Some(fcr.2),
                detail: Some(format!("{} %", (share * 100.0).round())),
            },
            CheckView {
                id: "order-size",
                passed: max_mw == 0 || largest <= f64::from(max_mw) + 1e-9,
                value: largest,
                limit: (max_mw > 0).then_some(f64::from(max_mw)),
                detail: None,
            },
            CheckView {
                id: "units",
                passed: off_unit == 0,
                value: count(off_unit),
                limit: Some(0.0),
                detail: None,
            },
            CheckView {
                id: "energy-price-limits",
                passed: outside == 0,
                value: count(outside),
                limit: Some(0.0),
                detail: Some(format!("{lo} … {hi} EUR/MWh")),
            },
            CheckView {
                id: "gate",
                passed: now < plan.afrr_gate,
                #[expect(clippy::cast_precision_loss, reason = "seconds of a day")]
                value: (plan.afrr_gate - now).whole_seconds() as f64,
                limit: Some(0.0),
                detail: Some(rfc3339(plan.afrr_gate)),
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

    /// The families of `plan` with bids whose gate is still open.
    fn open_families(plan: &BalancingPlanned, now: OffsetDateTime) -> Vec<Family> {
        Family::ALL
            .into_iter()
            .filter(|f| now < f.gate(plan))
            .filter(|f| {
                plan.pools
                    .iter()
                    .any(|p| p.proposal.bids.iter().any(|b| Family::of(b.product) == *f))
            })
            .collect()
    }

    /// Releases the bids of `plan` whose gate is open if every check passes — one critical section
    /// with the halt (031-balancing-bids/SR-002).
    pub(super) fn balancing_release(
        &self,
        plan: &Arc<BalancingPlanned>,
        by: &str,
    ) -> Result<(), Rejection> {
        let _releases = lock(&self.releases);
        let mut balancing = lock(&self.balancing);
        let now = self.plans.forecasts().now();
        if let Some(r) = balancing.get(&plan.day)
            && Family::ALL.iter().any(|f| r.active(*f))
        {
            return Err(conflict(format!(
                "not released — the balancing bids of {} are already released (sha256:{})",
                plan.day, r.digest
            )));
        }
        let failing: Vec<String> = self
            .balancing_checks(plan)
            .into_iter()
            .filter(|c| !c.passed)
            .map(|c| match (c.id, c.detail) {
                ("gate", Some(d)) => format!("gate: closed at {d}"),
                (_, Some(d)) => format!("{}: {d}", c.id),
                (_, None) => format!("{}: {} (limit {})", c.id, c.value, c.limit.unwrap_or(0.0)),
            })
            .collect();
        if !failing.is_empty() {
            return Err(conflict(format!("not released — {}", failing.join("; "))));
        }
        let families = Self::open_families(plan, now);
        if families.is_empty() {
            return Err(conflict(
                "not released — no bids: the plan holds no reserve whose gate is open",
            ));
        }
        let digest = balancing_digest(plan, &families);
        let (bids, total): (usize, f64) = plan
            .pools
            .iter()
            .flat_map(|p| &p.proposal.bids)
            .filter(|b| families.contains(&Family::of(b.product)))
            .fold((0, 0.0), |(n, m), b| (n + 1, m + mw(b)));
        let st = plan.settings;
        let names: Vec<&str> = families.iter().map(|f| f.name()).collect();
        // The decision record: every input a replay needs (031-balancing-bids/SR-004).
        let text = format!(
            "day={} model={} risk={} decided={} round_trip={} cycle_cost={} max_order_mw={} n1={} rules=sha256:{} families={} bids={bids} mw={total} digest=sha256:{digest} controls={}",
            plan.day,
            plan.model,
            plan.risk.name(),
            rfc3339(plan.decided),
            st.round_trip_percent,
            st.cycle_cost,
            st.max_order_mw,
            st.reserve_n_minus_1,
            rules_fingerprint(),
            names.join(","),
            self.controls(plan.day).fingerprint,
        );
        let record = self
            .alarms
            .act(
                by,
                Action::Trading {
                    kind: Kind::ReleasedBalancing,
                    text,
                },
            )
            .map_err(|e| rejected(&e))?
            .ok_or_else(|| conflict("not released"))?;
        balancing.insert(
            plan.day,
            BalancingRelease {
                at: record.body.at,
                by: by.to_owned(),
                digest,
                plan: Arc::clone(plan),
                families,
                withdrawn: Vec::new(),
            },
        );
        Ok(())
    }

    /// Withdraws the released families whose gate has not passed; called by the halt, which holds
    /// the release lock (031-balancing-bids/SR-004).
    pub(super) fn withdraw_balancing(&self, at: i64, by: &str) -> Result<(), Rejection> {
        let now = self.plans.forecasts().now();
        let mut balancing = lock(&self.balancing);
        for (day, r) in balancing.iter_mut() {
            for family in Family::ALL {
                if !r.active(family) || now >= family.gate(&r.plan) {
                    continue;
                }
                let n = r
                    .plan
                    .pools
                    .iter()
                    .flat_map(|p| &p.proposal.bids)
                    .filter(|b| Family::of(b.product) == family)
                    .count();
                // "<day> balancing <family>:" — never "<day>:", which withdraws the day-ahead.
                let text = format!(
                    "{day} balancing {}: {n} bids withdrawn by the halt (sha256:{})",
                    family.name(),
                    r.digest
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
                r.withdrawn.push((family, at, by.to_owned()));
            }
        }
        Ok(())
    }

    /// Restores each balancing release of the last days from its record: the bids recomputed from
    /// the recorded inputs and checked against the digest; withdrawals as journaled (D32).
    pub(super) async fn restore_balancing(&self) {
        let now = self.plans.forecasts().now();
        let since = now.date() - time::Duration::days(2);
        let withdrawn: Vec<(u64, i64, String, String)> = self
            .alarms
            .records_of(Kind::Withdrawn)
            .into_iter()
            .map(|r| {
                (
                    r.seq,
                    r.body.at,
                    r.body.who.unwrap_or_default(),
                    r.body.text.unwrap_or_default(),
                )
            })
            .collect();
        let mut latest: BTreeMap<Date, flexpool_alarms::Record> = BTreeMap::new();
        for r in self.alarms.records_of(Kind::ReleasedBalancing) {
            let day = r.body.text.as_deref().and_then(|t| {
                fields(t).get("day").and_then(|d| {
                    Date::parse(d, time::macros::format_description!("[year]-[month]-[day]")).ok()
                })
            });
            if let Some(day) = day.filter(|d| *d >= since) {
                latest.insert(day, r);
            }
        }
        for (day, record) in latest {
            match self.rebuild_balancing(day, &record).await {
                Ok(mut r) => {
                    for f in Family::ALL {
                        let tag = format!("{day} balancing {}:", f.name());
                        if let Some((_, at, by, _)) = withdrawn
                            .iter()
                            .find(|(seq, _, _, t)| *seq > record.seq && t.starts_with(&tag))
                        {
                            r.withdrawn.push((f, *at, by.clone()));
                        }
                    }
                    tracing::info!(%day, "balancing release restored from the journal");
                    lock(&self.balancing).insert(day, r);
                }
                Err(e) => {
                    tracing::error!(%day, seq = record.seq, error = %e, "a balancing release in the journal cannot be restored: no plan holds its reserve");
                }
            }
        }
    }

    async fn rebuild_balancing(
        &self,
        day: Date,
        record: &flexpool_alarms::Record,
    ) -> Result<BalancingRelease, String> {
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let (plan, families) = self.recompute_balancing(day, &f).await?;
        let digest = balancing_digest(&plan, &families);
        if Some(format!("sha256:{digest}").as_str()) != f.get("digest").copied() {
            return Err("the recomputed bids differ from the recorded ones".into());
        }
        Ok(BalancingRelease {
            at: record.body.at,
            by: record.body.who.clone().unwrap_or_default(),
            digest,
            plan: Arc::new(plan),
            families,
            withdrawn: Vec::new(),
        })
    }

    async fn recompute_balancing(
        &self,
        day: Date,
        f: &BTreeMap<&str, &str>,
    ) -> Result<(BalancingPlanned, Vec<Family>), String> {
        let (model, risk, decided, settings, families) =
            recorded(f).ok_or("the record does not name every input")?;
        let plan = self
            .plans
            .balancing_now(day, model, risk, decided, settings)
            .await
            .map_err(|e| match e {
                Problem::NotFound(e) => e,
                Problem::Plan(e) => e.to_string(),
            })?;
        Ok((plan, families))
    }

    /// The balancing card of the book (031 FR-012).
    pub(super) fn balancing_view(
        &self,
        day: Date,
        planned: Option<Result<Arc<BalancingPlanned>, String>>,
    ) -> Option<BalancingView> {
        let planned = planned?;
        let f = self.plans.forecasts();
        let now = f.now();
        let rules = f.rules();
        let fcr_gate = rules.gate("fcr.gate", day).ok()?.0;
        let afrr_gate = rules.gate("afrr.gate", day).ok()?.0;
        let release = lock(&self.balancing).get(&day).cloned();
        let (published, pricing) = self.results(day);
        let base = |state: BalancingState, reason: Option<String>| BalancingView {
            state,
            reason,
            fcr_gate: rfc3339(fcr_gate),
            afrr_gate: rfc3339(afrr_gate),
            fcr_open: now < fcr_gate,
            afrr_open: now < afrr_gate,
            decided_at: None,
            issued_at: None,
            pools: Vec::new(),
            skipped: Vec::new(),
            checks: Vec::new(),
            can_release: false,
            expected_eur: 0.0,
            awarded_eur: None,
            release: None,
        };
        let active_release = release
            .as_ref()
            .is_some_and(|r| Family::ALL.iter().any(|f| r.active(*f)));
        // An active release shows what was released; otherwise the plan of now.
        let plan = match (&release, planned) {
            (Some(r), _) if active_release => Arc::clone(&r.plan),
            (_, Ok(p)) => p,
            (Some(r), Err(_)) => Arc::clone(&r.plan),
            (None, Err(e)) => return Some(base(BalancingState::Unavailable, Some(e))),
        };
        let state = if now < afrr_gate {
            BalancingState::Open
        } else {
            BalancingState::Closed
        };
        let shown = release.as_ref().filter(|r| Arc::ptr_eq(&r.plan, &plan));
        let active = |b: &Bid| shown.is_none_or(|r| r.families.contains(&Family::of(b.product)));
        let mut awarded_total: Option<f64> = None;
        let pools: Vec<BalancingPoolView> = plan
            .pools
            .iter()
            .map(|p| {
                let awarded = shown.and_then(|_| self.capacity_eur(day, &p.id));
                if let Some(a) = awarded {
                    *awarded_total.get_or_insert(0.0) += a;
                }
                self.pool_view(&plan, p, &published, pricing, shown, awarded, &active)
            })
            .collect();
        let checks = if active_release {
            Vec::new()
        } else {
            self.balancing_checks(&plan)
        };
        let can_release = !active_release
            && !Self::open_families(&plan, now).is_empty()
            && checks.iter().all(|c| c.passed);
        Some(BalancingView {
            decided_at: Some(rfc3339(plan.decided)),
            issued_at: Some(rfc3339(plan.issued_at)),
            expected_eur: r2(pools.iter().map(|p| p.expected_eur).sum()),
            awarded_eur: awarded_total.map(r2),
            skipped: plan.skipped.clone(),
            checks,
            can_release,
            pools,
            release: release.map(|r| BalancingReleaseView {
                by: r.by.clone(),
                at: unix(r.at),
                digest: r.digest.clone(),
                families: r.families.iter().map(|f| f.name().to_owned()).collect(),
                withdrawn: r
                    .withdrawn
                    .iter()
                    .map(|(f, at, by)| WithdrawnView {
                        family: f.name().to_owned(),
                        at: unix(*at),
                        by: by.clone(),
                    })
                    .collect(),
            }),
            ..base(state, None)
        })
    }

    #[expect(clippy::too_many_arguments, reason = "one pool's slice of the card")]
    fn pool_view(
        &self,
        plan: &BalancingPlanned,
        p: &BalancingPool,
        published: &[Option<Vec<f64>>; 3],
        pricing: [Pricing; 3],
        release: Option<&BalancingRelease>,
        awarded: Option<f64>,
        active: &dyn Fn(&Bid) -> bool,
    ) -> BalancingPoolView {
        let blocks = plan
            .blocks
            .iter()
            .enumerate()
            .map(|(blk, (start, end))| BalancingBlockView {
                start: rfc3339(*start),
                end: rfc3339(*end),
                bids: p
                    .proposal
                    .bids
                    .iter()
                    .filter(|b| b.block == blk && active(b))
                    .map(|b| {
                        let withdrawn = release.is_some_and(|r| {
                            r.withdrawn.iter().any(|w| w.0 == Family::of(b.product))
                        });
                        let award = release
                            .filter(|_| !withdrawn)
                            .and_then(|_| published[b.product].as_ref())
                            .and_then(|c| c.get(blk))
                            .map(|clearing| {
                                let won = price(b) <= clearing + 1e-9;
                                let paid = match pricing[b.product] {
                                    Pricing::PayAsCleared => *clearing,
                                    Pricing::PayAsBid => price(b),
                                };
                                AwardView {
                                    clearing: *clearing,
                                    awarded: won,
                                    paid: won.then_some(paid),
                                    revenue_eur: if won { r2(mw(b) * paid) } else { 0.0 },
                                }
                            });
                        BidView {
                            product: PRODUCTS[b.product],
                            mw: mw(b),
                            price: b.price.to_string(),
                            cost: r2(b.cost),
                            share: r2(b.share),
                            expected_eur: r2(b.expected),
                            energy_price: b.energy.map(|e| e.to_string()),
                            withdrawn,
                            award,
                        }
                    })
                    .collect(),
            })
            .collect();
        BalancingPoolView {
            pool: p.id.clone(),
            name: p.name.clone(),
            group_mw: r2(p.group_mw),
            direction_mw: r2(p.direction_mw),
            fcr_cap_mw: r2(p.offer.cap[FCR]),
            expected_eur: r2(p
                .proposal
                .bids
                .iter()
                .filter(|b| active(b))
                .map(|b| b.expected)
                .sum()),
            awarded_eur: awarded,
            blocks,
        }
    }

    /// Recomputes the day's balancing release from its record alone (031-balancing-bids/SR-004).
    pub(super) async fn replay_balancing(&self, day: Date) -> Option<BalancingReplayView> {
        let wanted = format!("day={day}");
        let record = self
            .alarms
            .records_of(Kind::ReleasedBalancing)
            .into_iter()
            .rfind(|r| {
                r.body
                    .text
                    .as_deref()
                    .is_some_and(|t| t.split_whitespace().any(|f| f == wanted))
            })?;
        let text = record.body.text.clone().unwrap_or_default();
        let f = fields(&text);
        let recorded = f
            .get("digest")
            .map(|d| d.trim_start_matches("sha256:").to_owned())
            .unwrap_or_default();
        let (recomputed, difference) = match self.recompute_balancing(day, &f).await {
            Ok((plan, families)) => (Some(balancing_digest(&plan, &families)), None),
            Err(e) => (None, Some(e)),
        };
        Some(BalancingReplayView {
            seq: record.seq,
            at: unix(record.body.at),
            by: record.body.who.clone().unwrap_or_default(),
            identical: recomputed.as_deref() == Some(recorded.as_str()),
            digest_recorded: recorded,
            digest_recomputed: recomputed,
            families: f
                .get("families")
                .map(|v| v.split(',').map(str::to_owned).collect())
                .unwrap_or_default(),
            difference,
        })
    }
}

// ── views ──────────────────────────────────────────────────────────────────────────────────────

/// Where the balancing card stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum BalancingState {
    /// A gate is open.
    Open,
    /// Both gates have passed.
    Closed,
    /// No plan: `reason` says why.
    Unavailable,
}

/// The award of one bid, once its product's results are known.
#[derive(Debug, Serialize, ToSchema)]
pub struct AwardView {
    /// The clearing price, €/MW for the block.
    pub clearing: f64,
    /// The bid was at or below the clearing price.
    pub awarded: bool,
    /// What each awarded MW is paid: the clearing price (FCR) or the bid (aFRR).
    pub paid: Option<f64>,
    /// MW × paid, €.
    pub revenue_eur: f64,
}

/// One capacity bid.
#[derive(Debug, Serialize, ToSchema)]
pub struct BidView {
    /// `fcr`, `afrr-pos` or `afrr-neg`.
    pub product: &'static str,
    /// MW.
    pub mw: f64,
    /// €/MW for the block, on the price step.
    pub price: String,
    /// What one more MW costs the energy plan, €/MW for the block: where the price starts.
    pub cost: f64,
    /// Share of past clearing prices at or above the price.
    pub share: f64,
    /// Expected capacity payment, €.
    pub expected_eur: f64,
    /// aFRR: the energy price, €/MWh (aFRR⁻: what the provider pays per MWh taken).
    pub energy_price: Option<String>,
    /// Withdrawn by a halt.
    pub withdrawn: bool,
    /// After the results.
    pub award: Option<AwardView>,
}

/// One 4-hour product.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalancingBlockView {
    /// Start (RFC 3339).
    pub start: String,
    /// End.
    pub end: String,
    /// The bids of this block.
    pub bids: Vec<BidView>,
}

/// One pool's balancing bids.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalancingPoolView {
    /// Pool id.
    pub pool: String,
    /// Pool name.
    pub name: String,
    /// The reserve group's batteries' rated power, MW.
    pub group_mw: f64,
    /// The reserve per direction allowed (after N-1), MW.
    pub direction_mw: f64,
    /// The FCR allowed (the battery share), MW.
    pub fcr_cap_mw: f64,
    /// Expected capacity payment of the bids, €.
    pub expected_eur: f64,
    /// Awarded capacity payment, once any results are known, €.
    pub awarded_eur: Option<f64>,
    /// The six 4-hour products.
    pub blocks: Vec<BalancingBlockView>,
}

/// A family withdrawn by a halt.
#[derive(Debug, Serialize, ToSchema)]
pub struct WithdrawnView {
    /// `fcr` or `afrr`.
    pub family: String,
    /// When (RFC 3339).
    pub at: String,
    /// By whom.
    pub by: String,
}

/// The balancing release of a day.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalancingReleaseView {
    /// Released by.
    pub by: String,
    /// When (RFC 3339).
    pub at: String,
    /// SHA-256 over the released bids.
    pub digest: String,
    /// `fcr`, `afrr`: the families released.
    pub families: Vec<String>,
    /// Families withdrawn by a halt.
    pub withdrawn: Vec<WithdrawnView>,
}

/// The balancing card: FCR and aFRR capacity bids for the day (031).
#[derive(Debug, Serialize, ToSchema)]
pub struct BalancingView {
    /// Open, closed or unavailable.
    pub state: BalancingState,
    /// Why there is no plan.
    pub reason: Option<String>,
    /// The FCR gate (RFC 3339).
    pub fcr_gate: String,
    /// The aFRR capacity gate.
    pub afrr_gate: String,
    /// The FCR gate is open.
    pub fcr_open: bool,
    /// The aFRR gate is open.
    pub afrr_open: bool,
    /// The plan's decision instant.
    pub decided_at: Option<String>,
    /// The day-ahead forecast's issue time the plan used.
    pub issued_at: Option<String>,
    /// Per pool with a reserve group.
    pub pools: Vec<BalancingPoolView>,
    /// Pools that offer nothing, and why: `no-reserve-group`, `several-reserve-groups`,
    /// `no-batteries-in-group`, `n-minus-1`, `too-small`, `no-batteries`.
    pub skipped: Vec<crate::plan::SkippedView>,
    /// The checks before release.
    pub checks: Vec<CheckView>,
    /// Every check passes and some bid's gate is open.
    pub can_release: bool,
    /// Expected capacity payment, €.
    pub expected_eur: f64,
    /// Awarded capacity payment once any results are known, €.
    pub awarded_eur: Option<f64>,
    /// The release.
    pub release: Option<BalancingReleaseView>,
}

/// A balancing release recomputed from its record.
#[derive(Debug, Serialize, ToSchema)]
pub struct BalancingReplayView {
    /// The record's sequence number.
    pub seq: u64,
    /// Recorded at.
    pub at: String,
    /// Released by.
    pub by: String,
    /// The families released.
    pub families: Vec<String>,
    /// The bids' fingerprint then.
    pub digest_recorded: String,
    /// Recomputed from the record's inputs, if they still can be.
    pub digest_recomputed: Option<String>,
    /// The bids are the same.
    pub identical: bool,
    /// Why they could not be recomputed.
    pub difference: Option<String>,
}

/// Releases the day's balancing bids whose gate is open after every check (031-balancing-bids/SR-002).
/// A person's decision: no MCP tool (031-balancing-bids/SR-001).
#[utoipa::path(post, path = "/api/v1/book/balancing/release", tag = "book", request_body = ReleaseRequest,
    responses((status = 200, description = "Released and journaled", body = BookView),
              (status = 404, description = "No balancing plan", body = crate::ProblemSchema),
              (status = 409, description = "Halted, both gates passed, already released or a check failed", body = crate::ProblemSchema),
              (status = 415, description = "Body is not JSON", body = crate::ProblemSchema)))]
pub(super) async fn release_balancing(
    State(b): State<Arc<Book>>,
    identity: Option<Extension<Identity>>,
    Json(req): Json<ReleaseRequest>,
) -> Response {
    b.ready().await;
    let q = PlanParams {
        day: req.day,
        model: req.model,
        risk: req.risk,
    };
    let (day, model, risk) = match crate::plan::parse(b.plans.forecasts(), &q) {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let plan = match b.balancing_plan(day, &model, risk).await {
        Some(Ok(p)) => p,
        Some(Err(e)) => return ClientError::new(ErrorCode::NotFound, e).into_response(),
        None => {
            return ClientError::new(ErrorCode::NotFound, format!("no balancing rules for {day}"))
                .into_response();
        }
    };
    let by = who(identity);
    let b2 = Arc::clone(&b);
    match tokio::task::spawn_blocking(move || b2.balancing_release(&plan, &by)).await {
        Ok(Ok(())) => {
            get_book(
                State(b),
                Query(PlanParams {
                    day: Some(day.to_string()),
                    model: q.model,
                    risk: q.risk,
                }),
            )
            .await
        }
        Ok(Err(r)) => *r,
        Err(_) => ClientError::new(ErrorCode::Internal, "the release failed").into_response(),
    }
}

/// Recomputes the day's balancing release from its journal record alone and compares the bids.
#[utoipa::path(get, path = "/api/v1/book/balancing/replay", tag = "book", params(DayParams),
    responses((status = 200, description = "The verdict with both fingerprints", body = BalancingReplayView),
              (status = 404, description = "No balancing release for the day", body = crate::ProblemSchema)))]
pub(super) async fn replay_balancing(
    State(b): State<Arc<Book>>,
    Query(q): Query<DayParams>,
) -> Response {
    let pq = PlanParams {
        day: q.day,
        model: None,
        risk: None,
    };
    let day = match crate::plan::parse(b.plans.forecasts(), &pq) {
        Ok((day, _, _)) => day,
        Err(e) => return e.into_response(),
    };
    match b.replay_balancing(day).await {
        Some(v) => Json(v).into_response(),
        None => ClientError::new(
            ErrorCode::NotFound,
            format!("no balancing release for {day} in the journal"),
        )
        .into_response(),
    }
}
