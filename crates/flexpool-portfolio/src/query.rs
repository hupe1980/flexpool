//! Summaries and cursor-paged queries over a portfolio.

use std::collections::BTreeMap;

use flexpool_core::{AssetId, Kw, Kwh, OwnerId, PoolId};
use serde::Serialize;

use crate::model::{Asset, AssetKind, Owner, Pool, Portfolio, ReserveGroup, Slice, TechnicalUnit};

/// Largest page.
pub const MAX_LIMIT: usize = 500;
/// Longest search text.
pub const MAX_QUERY: usize = 64;

/// One reserve group in a pool summary.
#[derive(Debug, Clone, Serialize)]
pub struct ReserveGroupSummary {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Technical units in it.
    pub technical_units: usize,
}

/// One pool with its aggregates.
#[derive(Debug, Clone, Serialize)]
pub struct PoolSummary {
    /// Id.
    pub id: PoolId,
    /// Name.
    pub name: String,
    /// Number of assets.
    pub assets: usize,
    /// Σ rated power.
    pub rated_kw: Kw,
    /// Σ battery energy.
    pub energy_kwh: Kwh,
    /// Assets per kind.
    pub kinds: BTreeMap<&'static str, usize>,
    /// Technical units in the pool.
    pub technical_units: usize,
    /// Reserve groups in the pool.
    pub reserve_groups: Vec<ReserveGroupSummary>,
}

/// The whole portfolio at a glance.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    /// Pools.
    pub pools: Vec<PoolSummary>,
    /// Number of owners.
    pub owners: usize,
    /// Number of assets.
    pub assets: usize,
    /// Σ rated power.
    pub rated_kw: Kw,
    /// Σ battery energy.
    pub energy_kwh: Kwh,
}

/// A filtered, cursor-paged asset query.
#[derive(Debug, Clone, Default)]
pub struct Query {
    /// Only this pool.
    pub pool: Option<String>,
    /// Only this kind.
    pub kind: Option<String>,
    /// Text matched against id, MaLo, SR-ID and TR-ID (case-insensitive).
    pub q: Option<String>,
    /// Start after this asset id.
    pub after: Option<String>,
    /// Page size (1–500).
    pub limit: Option<usize>,
}

/// Why a query was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum QueryError {
    /// Page size out of range.
    #[error("limit must be between 1 and {MAX_LIMIT}")]
    Limit,
    /// Search text too long.
    #[error("q must be at most {MAX_QUERY} characters")]
    Text,
    /// Unknown kind.
    #[error("kind {0:?} is not a known asset kind")]
    Kind(String),
}

/// One page of assets.
#[derive(Debug, Clone, Serialize)]
pub struct Page<'a> {
    /// The assets.
    pub items: Vec<&'a Asset>,
    /// Cursor for the next page, if there is one.
    pub next: Option<AssetId>,
}

/// An asset with everything around it.
#[derive(Debug, Clone, Serialize)]
pub struct AssetDetail<'a> {
    /// The asset.
    pub asset: &'a Asset,
    /// Its technical unit.
    pub technical_unit: &'a TechnicalUnit,
    /// Its reserve group, if any.
    pub reserve_group: Option<&'a ReserveGroup>,
    /// Its pool.
    pub pool: &'a Pool,
    /// Its owner.
    pub owner: &'a Owner,
    /// Its slices.
    pub slices: &'a [Slice],
}

impl Portfolio {
    /// One owner by id.
    #[must_use]
    pub fn owner(&self, id: &OwnerId) -> Option<&Owner> {
        self.owners.get(id)
    }

    /// Pools with counts and capacity sums, and the totals.
    #[must_use]
    pub fn summary(&self) -> Summary {
        let mut pools: BTreeMap<&PoolId, PoolSummary> = self
            .pools
            .values()
            .map(|p| {
                let rgs = self
                    .reserve_groups
                    .values()
                    .filter(|rg| rg.pool == p.id)
                    .map(|rg| ReserveGroupSummary {
                        id: rg.id.to_string(),
                        name: rg.name.clone(),
                        technical_units: self
                            .technical_units
                            .values()
                            .filter(|tu| tu.reserve_group.as_ref() == Some(&rg.id))
                            .count(),
                    })
                    .collect();
                let summary = PoolSummary {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    assets: 0,
                    rated_kw: Kw::ZERO,
                    energy_kwh: Kwh::ZERO,
                    kinds: BTreeMap::new(),
                    technical_units: self
                        .technical_units
                        .values()
                        .filter(|tu| tu.pool == p.id)
                        .count(),
                    reserve_groups: rgs,
                };
                (&p.id, summary)
            })
            .collect();
        let (mut rated, mut energy) = (Kw::ZERO, Kwh::ZERO);
        for a in self.assets.values() {
            rated = rated.checked_add(a.rated_kw).unwrap_or(rated);
            energy = energy
                .checked_add(a.energy_kwh.unwrap_or(Kwh::ZERO))
                .unwrap_or(energy);
            if let Some(s) = self.pool_of(a).and_then(|p| pools.get_mut(p)) {
                s.assets += 1;
                s.rated_kw = s.rated_kw.checked_add(a.rated_kw).unwrap_or(s.rated_kw);
                s.energy_kwh = s
                    .energy_kwh
                    .checked_add(a.energy_kwh.unwrap_or(Kwh::ZERO))
                    .unwrap_or(s.energy_kwh);
                *s.kinds.entry(a.kind.as_str()).or_default() += 1;
            }
        }
        Summary {
            pools: pools.into_values().collect(),
            owners: self.owners.len(),
            assets: self.assets.len(),
            rated_kw: rated,
            energy_kwh: energy,
        }
    }

    /// A page of assets matching `q`.
    ///
    /// # Errors
    /// [`QueryError`] for a limit outside 1–500, a search text over 64 characters or an unknown kind.
    pub fn query(&self, q: &Query) -> Result<Page<'_>, QueryError> {
        self.query_where(q, |_| true)
    }

    /// One page of assets matching `q` and `keep` (for example a live quality), sorted by id.
    ///
    /// # Errors
    /// [`QueryError`] for out-of-range limits, too-long text or an unknown kind.
    pub fn query_where(
        &self,
        q: &Query,
        keep: impl Fn(&Asset) -> bool,
    ) -> Result<Page<'_>, QueryError> {
        let limit = q.limit.unwrap_or(100);
        if !(1..=MAX_LIMIT).contains(&limit) {
            return Err(QueryError::Limit);
        }
        let text =
            q.q.as_deref()
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_ascii_lowercase);
        if text.as_ref().is_some_and(|t| t.chars().count() > MAX_QUERY) {
            return Err(QueryError::Text);
        }
        let kind = match q.kind.as_deref().filter(|k| !k.is_empty()) {
            None => None,
            Some(k) => Some(AssetKind::parse(k).ok_or_else(|| QueryError::Kind(k.to_owned()))?),
        };
        let pool = q.pool.as_deref().filter(|p| !p.is_empty());
        let start = q.after.as_deref().and_then(|a| AssetId::parse(a).ok());
        let range = match &start {
            Some(a) => self
                .assets
                .range::<AssetId, _>((std::ops::Bound::Excluded(a), std::ops::Bound::Unbounded)),
            None => self.assets.range::<AssetId, _>(..),
        };
        let mut items = Vec::with_capacity(limit);
        let mut next = None;
        for (_, a) in range {
            let matches = kind.is_none_or(|k| a.kind == k)
                && pool.is_none_or(|p| self.pool_of(a).is_some_and(|ap| ap.as_str() == p))
                && text.as_ref().is_none_or(|t| {
                    a.id.as_str().contains(t.as_str())
                        || [&a.malo, &a.sr_id, &a.tr_id].iter().any(|v| {
                            v.as_ref()
                                .is_some_and(|v| v.to_ascii_lowercase().contains(t.as_str()))
                        })
                })
                && keep(a);
            if !matches {
                continue;
            }
            if items.len() == limit {
                next = items.last().map(|last: &&Asset| last.id.clone());
                break;
            }
            items.push(a);
        }
        Ok(Page { items, next })
    }

    /// An asset with its path, owner and slices.
    #[must_use]
    pub fn detail(&self, id: &AssetId) -> Option<AssetDetail<'_>> {
        let asset = self.assets.get(id)?;
        let technical_unit = self.technical_units.get(&asset.technical_unit)?;
        Some(AssetDetail {
            asset,
            technical_unit,
            reserve_group: technical_unit
                .reserve_group
                .as_ref()
                .and_then(|rg| self.reserve_groups.get(rg)),
            pool: self.pools.get(&technical_unit.pool)?,
            owner: self.owners.get(&asset.owner)?,
            slices: self.slices.get(id).map_or(&[], Vec::as_slice),
        })
    }
}
