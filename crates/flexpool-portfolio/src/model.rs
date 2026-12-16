//! The validated portfolio.

use std::collections::BTreeMap;

use flexpool_core::{AssetId, Kw, Kwh, OwnerId, PoolId, ReserveGroupId, SliceId, TechnicalUnitId};
use rubo4e::identifiers::{BilanzierungsgebietId, BilanzkreisId, EicCode, MarktpartnerId};
use rust_decimal::Decimal;
use serde::Serialize;

/// What an asset is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AssetKind {
    /// Battery storage.
    Battery,
    /// Photovoltaic generation.
    Pv,
    /// Wind generation.
    Wind,
    /// Flexible consumption.
    Load,
    /// Combined heat and power.
    Chp,
    /// EV charging point or site.
    EvCharger,
    /// Heat pump.
    HeatPump,
}

impl AssetKind {
    /// Every kind, in a stable order.
    pub const ALL: [Self; 7] = [
        Self::Battery,
        Self::Pv,
        Self::Wind,
        Self::Load,
        Self::Chp,
        Self::EvCharger,
        Self::HeatPump,
    ];

    /// The kind as written in files and the API.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Battery => "battery",
            Self::Pv => "pv",
            Self::Wind => "wind",
            Self::Load => "load",
            Self::Chp => "chp",
            Self::EvCharger => "ev-charger",
            Self::HeatPump => "heat-pump",
        }
    }

    /// Parses a kind.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// An asset owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Owner {
    /// Id.
    pub id: OwnerId,
    /// Display name.
    pub name: String,
    /// A household (a person): its units and meters are personal data (GDPR), and erasing the
    /// person removes them.
    pub household: bool,
}

/// A pool: the unit flexpool markets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Pool {
    /// Id.
    pub id: PoolId,
    /// Display name.
    pub name: String,
    /// Where its Fahrplan is nominated, if the operator named it.
    pub fahrplan: Option<FahrplanRoute>,
}

/// The parties of a pool's schedule nomination (ESS): selling, the pool's Bilanzkreis delivers to
/// the counterparty; buying, the reverse.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FahrplanRoute {
    /// The pool's Bilanzkreis: the schedule's sender (TSOs' Fahrplananmeldung v4.6, A.2.1.1 f), out
    /// when selling, in when buying.
    pub balance_group: BilanzkreisId,
    /// The other Bilanzkreis: in when selling, out when buying.
    pub counterparty: BilanzkreisId,
    /// The control area (EIC object type Y).
    pub control_area: BilanzierungsgebietId,
    /// The TSO, the schedule's receiver (EIC object type X).
    pub tso: EicCode,
    /// The TSO's market-partner id: the AS4 recipient.
    pub tso_mp_id: MarktpartnerId,
    /// Who transmits the schedule over AS4 and authenticates as itself (the BKV or its service
    /// provider), by market-partner id; `None`: mako's own identity. Never the document's sender.
    pub submitter: Option<MarktpartnerId>,
}

impl FahrplanRoute {
    /// The ESS document's sender: the pool's Bilanzkreis.
    #[must_use]
    pub fn sender(&self) -> &BilanzkreisId {
        &self.balance_group
    }
}

/// A reserve group in a pool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReserveGroup {
    /// Id.
    pub id: ReserveGroupId,
    /// The pool.
    pub pool: PoolId,
    /// Display name.
    pub name: String,
    /// The balancing products it is prequalified for; both when the file names none.
    pub products: Vec<ReserveProduct>,
}

/// A balancing product family a reserve group is prequalified for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReserveProduct {
    /// Frequency containment reserve.
    Fcr,
    /// Automatic frequency restoration reserve, both directions.
    Afrr,
}

impl ReserveProduct {
    /// Parses `fcr` or `afrr`.
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "fcr" => Some(Self::Fcr),
            "afrr" => Some(Self::Afrr),
            _ => None,
        }
    }
}

/// A technical unit in a pool, optionally prequalified into a reserve group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TechnicalUnit {
    /// Id.
    pub id: TechnicalUnitId,
    /// The pool.
    pub pool: PoolId,
    /// The reserve group, if prequalified into one (same pool).
    pub reserve_group: Option<ReserveGroupId>,
    /// Display name.
    pub name: String,
    /// TR-ID of the technical resource, if assigned.
    pub tr_id: Option<String>,
}

/// An asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Asset {
    /// Id.
    pub id: AssetId,
    /// Kind.
    pub kind: AssetKind,
    /// The technical unit.
    pub technical_unit: TechnicalUnitId,
    /// The owner.
    pub owner: OwnerId,
    /// Rated power.
    pub rated_kw: Kw,
    /// Usable energy (batteries only).
    pub energy_kwh: Option<Kwh>,
    /// Market location id.
    pub malo: Option<String>,
    /// Steuerbare Ressource id.
    pub sr_id: Option<String>,
    /// Technische Ressource id.
    pub tr_id: Option<String>,
    /// The UFTP entity address of the congestion point the asset sits behind, if it takes part
    /// in a local flexibility market.
    pub congestion_point: Option<String>,
}

/// A share of an asset's power and energy with its own owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Slice {
    /// Id.
    pub id: SliceId,
    /// The asset.
    pub asset: AssetId,
    /// The owner of this share.
    pub owner: OwnerId,
    /// Share of the rated power, in (0, 1].
    #[serde(with = "rust_decimal::serde::str")]
    pub power_share: Decimal,
    /// Share of the energy, in [0, 1].
    #[serde(with = "rust_decimal::serde::str")]
    pub energy_share: Decimal,
    /// Whether the slice was implied (one slice, 100 %, the asset's owner).
    pub implicit: bool,
}

/// A validated, indexed portfolio.
#[derive(Debug, Clone, Default)]
pub struct Portfolio {
    pub(crate) owners: BTreeMap<OwnerId, Owner>,
    pub(crate) pools: BTreeMap<PoolId, Pool>,
    pub(crate) reserve_groups: BTreeMap<ReserveGroupId, ReserveGroup>,
    pub(crate) technical_units: BTreeMap<TechnicalUnitId, TechnicalUnit>,
    pub(crate) assets: BTreeMap<AssetId, Asset>,
    pub(crate) slices: BTreeMap<AssetId, Vec<Slice>>,
}

impl Portfolio {
    /// Owners by id.
    pub fn owners(&self) -> impl Iterator<Item = &Owner> {
        self.owners.values()
    }

    /// Pools by id.
    pub fn pools(&self) -> impl Iterator<Item = &Pool> {
        self.pools.values()
    }

    /// Assets by id.
    pub fn assets(&self) -> impl Iterator<Item = &Asset> {
        self.assets.values()
    }

    /// One asset.
    #[must_use]
    pub fn asset(&self, id: &AssetId) -> Option<&Asset> {
        self.assets.get(id)
    }

    /// Whether an asset sits in a home: its owner is a household, so anything about the asset
    /// alone is personal data.
    #[must_use]
    pub fn in_home(&self, asset: &Asset) -> bool {
        self.owners.get(&asset.owner).is_some_and(|o| o.household)
    }

    /// Reserve groups by id.
    pub fn reserve_groups(&self) -> impl Iterator<Item = &ReserveGroup> {
        self.reserve_groups.values()
    }

    /// The reserve group an asset is prequalified in (through its technical unit).
    #[must_use]
    pub fn reserve_group_of(&self, asset: &Asset) -> Option<&ReserveGroup> {
        self.technical_units
            .get(&asset.technical_unit)
            .and_then(|tu| tu.reserve_group.as_ref())
            .and_then(|rg| self.reserve_groups.get(rg))
    }

    /// The pool an asset belongs to (through its technical unit).
    #[must_use]
    pub fn pool_of(&self, asset: &Asset) -> Option<&PoolId> {
        self.technical_units
            .get(&asset.technical_unit)
            .map(|tu| &tu.pool)
    }
}
