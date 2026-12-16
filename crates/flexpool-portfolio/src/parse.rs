//! Parsing and validation: every problem at once, each with file, line and column.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use flexpool_core::{AssetId, Kw, Kwh, OwnerId, PoolId, ReserveGroupId, SliceId, TechnicalUnitId};
use rubo4e::identifiers::{
    BilanzierungsgebietId, BilanzkreisId, EicCode, EicType, MaloId, MarktpartnerId, SrId, TrId,
};
use rust_decimal::Decimal;
use serde::Deserialize;
use toml::Spanned;

use crate::model::{
    Asset, AssetKind, FahrplanRoute, Owner, Pool, Portfolio, ReserveGroup, ReserveProduct, Slice,
    TechnicalUnit,
};

/// The portfolio file name.
pub const PORTFOLIO_FILE: &str = "portfolio.toml";
/// The asset file name.
pub const ASSETS_FILE: &str = "assets.csv";

const COLUMNS: [&str; 9] = [
    "id",
    "kind",
    "technical_unit",
    "owner",
    "rated_kw",
    "energy_kwh",
    "malo",
    "sr_id",
    "tr_id",
];

/// Columns a file may leave out.
const OPTIONAL_COLUMNS: [&str; 1] = [
    // The UFTP entity address of the congestion point the asset sits behind (flexibility market).
    "congestion_point",
];

/// A UFTP entity address: `ean.<18 digits>` or `ea1.<yyyy-mm>.<domain>:<id>` (UFTP 3.1 § 4.2.2).
fn entity_address(s: &str) -> bool {
    if let Some(digits) = s.strip_prefix("ean.") {
        return digits.len() == 18 && digits.bytes().all(|b| b.is_ascii_digit());
    }
    let Some(rest) = s.strip_prefix("ea1.") else {
        return false;
    };
    let (month, rest) = rest.split_at_checked(7).unwrap_or(("", ""));
    let month_ok = month.len() == 7
        && month.bytes().enumerate().all(|(i, b)| {
            if i == 4 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        });
    let Some((domain, id)) = rest.strip_prefix('.').and_then(|r| r.split_once(':')) else {
        return false;
    };
    month_ok
        && s.len() <= 128
        && !domain.is_empty()
        && domain
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        && !id.is_empty()
        && !id.chars().any(char::is_whitespace)
}

/// One problem in a portfolio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// File name.
    pub file: &'static str,
    /// 1-based line, 0 for the whole file.
    pub line: usize,
    /// CSV column, if any.
    pub column: Option<&'static str>,
    /// What is wrong.
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.line, self.column) {
            (0, _) => write!(f, "{}: {}", self.file, self.message),
            (l, Some(c)) => write!(f, "{}:{l} [{c}]: {}", self.file, self.message),
            (l, None) => write!(f, "{}:{l}: {}", self.file, self.message),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    #[serde(default)]
    owner: Vec<RawOwner>,
    #[serde(default)]
    pool: Vec<RawPool>,
    #[serde(default)]
    reserve_group: Vec<RawReserveGroup>,
    #[serde(default)]
    technical_unit: Vec<RawTechnicalUnit>,
    #[serde(default)]
    slice: Vec<RawSlice>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOwner {
    id: Spanned<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    household: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPool {
    id: Spanned<String>,
    #[serde(default)]
    name: String,
    fahrplan: Option<RawRoute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRoute {
    /// Removed (049): read only to refuse it with the reason.
    sender: Option<Spanned<String>>,
    submitter: Option<Spanned<String>>,
    balance_group: Spanned<String>,
    counterparty: Spanned<String>,
    control_area: Spanned<String>,
    tso: Spanned<String>,
    tso_mp_id: Spanned<String>,
}

/// A pool's Fahrplan route, every code checked as mako checks it; `None` after reporting.
fn route(r: &RawRoute, lines: &Lines<'_>, c: &mut Collector) -> Option<FahrplanRoute> {
    fn field<T, E: fmt::Display>(
        name: &str,
        raw: &Spanned<String>,
        what: &str,
        parse: impl Fn(&str) -> Result<T, E>,
        lines: &Lines<'_>,
        c: &mut Collector,
    ) -> Option<T> {
        parse(raw.get_ref())
            .map_err(|e| {
                c.toml(
                    lines.of(raw.span().start),
                    format!("fahrplan.{name} {:?}: {e}; expected {what}", raw.get_ref()),
                );
            })
            .ok()
    }
    const PARTY: &str = "a 16-character EIC with object type X and a valid check character";
    let party = |s: &str| match EicCode::new(s) {
        Ok(e) if e.eic_type() == EicType::Party => Ok(e),
        Ok(e) => Err(format!("object type {}", e.type_char())),
        Err(e) => Err(e.to_string()),
    };
    const GROUP: &str = "a 16-character EIC with object type X or Y and a valid check character";
    // The TSOs name the Bilanzkreis the schedule is sent for as its sender (Prozessbeschreibung
    // Fahrplananmeldung v4.6, Annex A.2.1.1 f): the pool's balance group, never a third party.
    // Every problem of the route is reported in one pass; `ok` turns false on any.
    let mut ok = true;
    if let Some(sender) = &r.sender {
        c.toml(
            lines.of(sender.span().start),
            "fahrplan.sender is not a field: the balance group sends the schedule (TSOs' \
             Fahrplananmeldung v4.6, A.2.1.1 f); a service provider that transmits it is the \
             `submitter` (its MP-ID)"
                .to_owned(),
        );
        ok = false;
    }
    let balance_group = field(
        "balance_group",
        &r.balance_group,
        GROUP,
        BilanzkreisId::new,
        lines,
        c,
    );
    let counterparty = field(
        "counterparty",
        &r.counterparty,
        GROUP,
        BilanzkreisId::new,
        lines,
        c,
    );
    let control_area = field(
        "control_area",
        &r.control_area,
        "a 16-character EIC with object type Y and a valid check character",
        BilanzierungsgebietId::new,
        lines,
        c,
    );
    let tso = field("tso", &r.tso, PARTY, party, lines, c);
    let tso_mp_id = field(
        "tso_mp_id",
        &r.tso_mp_id,
        "13 digits with a BDEW or GLN check digit",
        MarktpartnerId::new_checked,
        lines,
        c,
    );
    if let (Some(a), Some(b)) = (&balance_group, &counterparty)
        && a == b
    {
        c.toml(
            lines.of(r.counterparty.span().start),
            format!("fahrplan.counterparty {b} is the pool's own Bilanzkreis"),
        );
        ok = false;
    }
    // Since rubo4e 0.16 a Bilanzkreis may be a Y code (BDEW-AWH EIC-Vergabe § 3.5.1), as the
    // control area is: the type alone no longer tells them apart.
    for (spanned, party, name) in [
        (&r.balance_group, balance_group.as_ref(), "balance_group"),
        (&r.counterparty, counterparty.as_ref(), "counterparty"),
    ] {
        if let (Some(b), Some(a)) = (party, &control_area)
            && b.as_ref() == a.as_ref()
        {
            c.toml(
                lines.of(spanned.span().start),
                format!("fahrplan.{name} {b} is the control area, not a Bilanzkreis"),
            );
            ok = false;
        }
    }
    let submitter = match &r.submitter {
        None => None,
        Some(raw) => match field(
            "submitter",
            raw,
            "13 digits with a BDEW or GLN check digit",
            MarktpartnerId::new_checked,
            lines,
            c,
        ) {
            None => {
                ok = false;
                None
            }
            Some(id) if tso_mp_id.as_ref() == Some(&id) => {
                c.toml(
                    lines.of(raw.span().start),
                    format!("fahrplan.submitter {id} is the TSO's MP-ID, the schedule's recipient"),
                );
                ok = false;
                None
            }
            Some(id) => Some(id),
        },
    };
    if !ok {
        return None;
    }
    Some(FahrplanRoute {
        submitter,
        balance_group: balance_group?,
        counterparty: counterparty?,
        control_area: control_area?,
        tso: tso?,
        tso_mp_id: tso_mp_id?,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReserveGroup {
    id: Spanned<String>,
    pool: String,
    #[serde(default)]
    name: String,
    products: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTechnicalUnit {
    id: Spanned<String>,
    pool: String,
    reserve_group: Option<String>,
    #[serde(default)]
    name: String,
    tr_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSlice {
    id: Spanned<String>,
    asset: String,
    owner: String,
    power_share: String,
    energy_share: String,
}

pub(crate) struct Lines<'a>(pub(crate) &'a str);

impl Lines<'_> {
    pub(crate) fn of(&self, offset: usize) -> usize {
        self.0.as_bytes()[..offset.min(self.0.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    }
}

struct Collector(Vec<Problem>);

impl Collector {
    fn toml(&mut self, line: usize, message: impl Into<String>) {
        self.0.push(Problem {
            file: PORTFOLIO_FILE,
            line,
            column: None,
            message: message.into(),
        });
    }
    fn csv(&mut self, line: usize, column: Option<&'static str>, message: impl Into<String>) {
        self.0.push(Problem {
            file: ASSETS_FILE,
            line,
            column,
            message: message.into(),
        });
    }
}

fn id<T>(
    parse: impl Fn(String) -> Result<T, flexpool_core::IdError>,
    raw: &str,
    c: &mut Collector,
    line: usize,
) -> Option<T> {
    match parse(raw.to_owned()) {
        Ok(v) => Some(v),
        Err(e) => {
            c.toml(line, e.to_string());
            None
        }
    }
}

fn share(raw: &str, zero_ok: bool) -> Result<Decimal, String> {
    let d = flexpool_core::parse_plain(raw.trim())
        .ok_or_else(|| format!("{raw:?} is not a plain decimal share"))?;
    let ok = if zero_ok {
        d >= Decimal::ZERO
    } else {
        d > Decimal::ZERO
    };
    if ok && d <= Decimal::ONE {
        Ok(d)
    } else {
        Err(format!(
            "share {d} must be in {}0, 1]",
            if zero_ok { "[" } else { "(" }
        ))
    }
}

/// Parses and validates a portfolio from the text of its two files.
///
/// # Errors
/// Every problem, in file and line order.
#[allow(
    clippy::too_many_lines,
    reason = "one pass over each file keeps the problem order readable"
)]
pub fn parse(portfolio_toml: &str, assets_csv: &str) -> Result<Portfolio, Vec<Problem>> {
    let mut c = Collector(Vec::new());
    let lines = Lines(portfolio_toml);
    let raw: RawFile = match toml::from_str(portfolio_toml) {
        Ok(r) => r,
        Err(e) => {
            c.toml(
                e.span().map_or(0, |s| lines.of(s.start)),
                e.message().to_owned(),
            );
            RawFile {
                owner: vec![],
                pool: vec![],
                reserve_group: vec![],
                technical_unit: vec![],
                slice: vec![],
            }
        }
    };
    let mut p = Portfolio::default();
    let mut seen_ids: BTreeMap<String, usize> = BTreeMap::new();
    // Reports a repeated id against its first declaration; only the first one enters the model,
    // so later checks compare against what the file declared first.
    let mut unique = |kind: &str, id: &str, line: usize, c: &mut Collector| -> bool {
        match seen_ids.entry(format!("{kind}/{id}")) {
            std::collections::btree_map::Entry::Occupied(first) => {
                c.toml(
                    line,
                    format!("duplicate {kind} id {id} (first at line {})", first.get()),
                );
                false
            }
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(line);
                true
            }
        }
    };

    for o in &raw.owner {
        let line = lines.of(o.id.span().start);
        let first = unique("owner", o.id.get_ref(), line, &mut c);
        if first && let Some(id) = id(OwnerId::parse, o.id.get_ref(), &mut c, line) {
            p.owners.insert(
                id.clone(),
                Owner {
                    id,
                    name: o.name.clone(),
                    household: o.household,
                },
            );
        }
    }
    for pool in &raw.pool {
        let line = lines.of(pool.id.span().start);
        let first = unique("pool", pool.id.get_ref(), line, &mut c);
        if first && let Some(id) = id(PoolId::parse, pool.id.get_ref(), &mut c, line) {
            p.pools.insert(
                id.clone(),
                Pool {
                    id,
                    name: pool.name.clone(),
                    fahrplan: pool
                        .fahrplan
                        .as_ref()
                        .and_then(|r| route(r, &lines, &mut c)),
                },
            );
        }
    }
    for rg in &raw.reserve_group {
        let line = lines.of(rg.id.span().start);
        let first = unique("reserve group", rg.id.get_ref(), line, &mut c);
        let pool = PoolId::parse(rg.pool.clone())
            .ok()
            .filter(|id| p.pools.contains_key(id));
        if pool.is_none() {
            c.toml(
                line,
                format!(
                    "reserve group {} references unknown pool {}",
                    rg.id.get_ref(),
                    rg.pool
                ),
            );
        }
        let mut products = Vec::new();
        for name in rg
            .products
            .as_deref()
            .unwrap_or(&["fcr".to_owned(), "afrr".to_owned()])
        {
            match ReserveProduct::parse(name) {
                Some(pr) if !products.contains(&pr) => products.push(pr),
                Some(_) => {}
                None => c.toml(
                    line,
                    format!(
                        "reserve group {} names unknown product {name} (fcr or afrr)",
                        rg.id.get_ref()
                    ),
                ),
            }
        }
        if first
            && let (Some(id), Some(pool)) = (
                id(ReserveGroupId::parse, rg.id.get_ref(), &mut c, line),
                pool,
            )
        {
            p.reserve_groups.insert(
                id.clone(),
                ReserveGroup {
                    id,
                    pool,
                    name: rg.name.clone(),
                    products,
                },
            );
        }
    }
    for tu in &raw.technical_unit {
        let line = lines.of(tu.id.span().start);
        let first = unique("technical unit", tu.id.get_ref(), line, &mut c);
        let pool = PoolId::parse(tu.pool.clone())
            .ok()
            .filter(|id| p.pools.contains_key(id));
        if pool.is_none() {
            c.toml(
                line,
                format!(
                    "technical unit {} references unknown pool {}",
                    tu.id.get_ref(),
                    tu.pool
                ),
            );
        }
        let rg = match &tu.reserve_group {
            None => None,
            Some(rg) => match ReserveGroupId::parse(rg.clone())
                .ok()
                .and_then(|id| p.reserve_groups.get(&id))
            {
                None => {
                    c.toml(
                        line,
                        format!(
                            "technical unit {} references unknown reserve group {rg}",
                            tu.id.get_ref()
                        ),
                    );
                    None
                }
                Some(found) if pool.as_ref() != Some(&found.pool) => {
                    c.toml(
                        line,
                        format!(
                            "reserve group {rg} is in pool {}, not in pool {}",
                            found.pool, tu.pool
                        ),
                    );
                    None
                }
                Some(found) => Some(found.id.clone()),
            },
        };
        if let Some(tr) = &tu.tr_id
            && let Err(e) = TrId::new(tr)
        {
            c.toml(line, format!("tr_id {tr:?}: {e}"));
        }
        if first
            && let (Some(id), Some(pool)) = (
                id(TechnicalUnitId::parse, tu.id.get_ref(), &mut c, line),
                pool,
            )
        {
            p.technical_units.insert(
                id.clone(),
                TechnicalUnit {
                    id,
                    pool,
                    reserve_group: rg,
                    name: tu.name.clone(),
                    tr_id: tu.tr_id.clone(),
                },
            );
        }
    }

    parse_assets(assets_csv, &mut p, &mut c);

    // Explicit slices replace the implicit 100 % slice of their asset.
    let mut explicit: BTreeMap<AssetId, Vec<Slice>> = BTreeMap::new();
    for s in &raw.slice {
        let line = lines.of(s.id.span().start);
        if !unique("slice", s.id.get_ref(), line, &mut c) {
            continue;
        }
        let asset = AssetId::parse(s.asset.clone())
            .ok()
            .filter(|a| p.assets.contains_key(a));
        if asset.is_none() {
            c.toml(
                line,
                format!(
                    "slice {} references unknown asset {}",
                    s.id.get_ref(),
                    s.asset
                ),
            );
        }
        let owner = OwnerId::parse(s.owner.clone())
            .ok()
            .filter(|o| p.owners.contains_key(o));
        if owner.is_none() {
            c.toml(
                line,
                format!(
                    "slice {} references unknown owner {}",
                    s.id.get_ref(),
                    s.owner
                ),
            );
        }
        let power = share(&s.power_share, false)
            .map_err(|m| c.toml(line, format!("power_share: {m}")))
            .ok();
        let energy = share(&s.energy_share, true)
            .map_err(|m| c.toml(line, format!("energy_share: {m}")))
            .ok();
        if let (Some(id), Some(asset), Some(owner), Some(power_share), Some(energy_share)) = (
            id(SliceId::parse, s.id.get_ref(), &mut c, line),
            asset,
            owner,
            power,
            energy,
        ) {
            explicit.entry(asset.clone()).or_default().push(Slice {
                id,
                asset,
                owner,
                power_share,
                energy_share,
                implicit: false,
            });
        }
    }
    for (asset, slices) in &explicit {
        let power: Decimal = slices.iter().map(|s| s.power_share).sum();
        let energy: Decimal = slices.iter().map(|s| s.energy_share).sum();
        if power > Decimal::ONE || energy > Decimal::ONE {
            let line = raw
                .slice
                .iter()
                .find(|s| s.asset == asset.as_str())
                .map_or(0, |s| lines.of(s.id.span().start));
            c.toml(
                line,
                format!("slices of asset {asset} exceed 100 % (power {power}, energy {energy})"),
            );
        }
    }
    for asset in p.assets.values() {
        let slices = match explicit.remove(&asset.id) {
            Some(slices) => slices,
            // The implicit slice shares its asset's id: slice ids are their own namespace and an
            // asset id is always a valid slug.
            None => match SliceId::parse(asset.id.as_str()) {
                Ok(id) => vec![Slice {
                    id,
                    asset: asset.id.clone(),
                    owner: asset.owner.clone(),
                    power_share: Decimal::ONE,
                    energy_share: Decimal::ONE,
                    implicit: true,
                }],
                Err(e) => {
                    c.csv(0, Some("id"), e.to_string());
                    Vec::new()
                }
            },
        };
        p.slices.insert(asset.id.clone(), slices);
    }

    if c.0.is_empty() {
        Ok(p)
    } else {
        c.0.sort_by(|a, b| (a.file, a.line).cmp(&(b.file, b.line)));
        Err(c.0)
    }
}

fn parse_assets(text: &str, p: &mut Portfolio, c: &mut Collector) {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = csv::ReaderBuilder::new()
        .trim(csv::Trim::All)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = match reader.headers() {
        Ok(h) => h.iter().map(str::to_owned).collect(),
        Err(e) => {
            c.csv(1, None, e.to_string());
            return;
        }
    };
    let mut index = BTreeMap::new();
    for col in COLUMNS {
        match headers.iter().position(|h| h == col) {
            Some(i) => {
                index.insert(col, i);
            }
            None if text.trim().is_empty() => return,
            None => c.csv(1, Some(col), format!("missing column {col}")),
        }
    }
    for col in OPTIONAL_COLUMNS {
        if let Some(i) = headers.iter().position(|h| h == col) {
            index.insert(col, i);
        }
    }
    for extra in headers
        .iter()
        .filter(|h| !COLUMNS.contains(&h.as_str()) && !OPTIONAL_COLUMNS.contains(&h.as_str()))
    {
        c.csv(1, None, format!("unknown column {extra}"));
    }
    if COLUMNS.iter().any(|col| !index.contains_key(col)) {
        return;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_malo: BTreeSet<String> = BTreeSet::new();
    for record in reader.records() {
        let record = match record {
            Ok(r) => r,
            Err(e) => {
                c.csv(
                    e.position()
                        .map_or(0, |pos| usize::try_from(pos.line()).unwrap_or(0)),
                    None,
                    e.to_string(),
                );
                continue;
            }
        };
        let line = record
            .position()
            .map_or(0, |pos| usize::try_from(pos.line()).unwrap_or(0));
        let get = |col: &str| index.get(col).and_then(|i| record.get(*i)).unwrap_or("");
        let opt = |col: &str| Some(get(col)).filter(|v| !v.is_empty()).map(str::to_owned);
        let raw_id = get("id");
        if let Some(first) = seen.insert(raw_id.to_owned(), line) {
            c.csv(
                line,
                Some("id"),
                format!("duplicate asset id {raw_id} (first at line {first})"),
            );
        }
        let id = AssetId::parse(raw_id)
            .map_err(|e| c.csv(line, Some("id"), e.to_string()))
            .ok();
        let kind = AssetKind::parse(get("kind"));
        if kind.is_none() {
            c.csv(
                line,
                Some("kind"),
                format!(
                    "{:?} is not one of {}",
                    get("kind"),
                    AssetKind::ALL.map(AssetKind::as_str).join(", ")
                ),
            );
        }
        let tu = TechnicalUnitId::parse(get("technical_unit"))
            .ok()
            .filter(|t| p.technical_units.contains_key(t));
        if tu.is_none() {
            c.csv(
                line,
                Some("technical_unit"),
                format!("unknown technical unit {:?}", get("technical_unit")),
            );
        }
        let owner = OwnerId::parse(get("owner"))
            .ok()
            .filter(|o| p.owners.contains_key(o));
        if owner.is_none() {
            c.csv(
                line,
                Some("owner"),
                format!("unknown owner {:?}", get("owner")),
            );
        }
        let rated = match flexpool_core::parse_plain(get("rated_kw")) {
            Some(d) if d > Decimal::ZERO => Some(Kw::new(d)),
            _ => {
                c.csv(
                    line,
                    Some("rated_kw"),
                    format!("{:?} must be a positive number of kW", get("rated_kw")),
                );
                None
            }
        };
        let energy = match (kind, opt("energy_kwh")) {
            (Some(AssetKind::Battery), None) => {
                c.csv(
                    line,
                    Some("energy_kwh"),
                    "a battery needs its usable energy in kWh",
                );
                None
            }
            (Some(AssetKind::Battery), Some(v)) => match flexpool_core::parse_plain(&v) {
                Some(d) if d > Decimal::ZERO => Some(Kwh::new(d)),
                _ => {
                    c.csv(
                        line,
                        Some("energy_kwh"),
                        format!("{v:?} must be a positive number of kWh"),
                    );
                    None
                }
            },
            (Some(k), Some(_)) => {
                c.csv(
                    line,
                    Some("energy_kwh"),
                    format!("only batteries have energy_kwh, not {}", k.as_str()),
                );
                None
            }
            _ => None,
        };
        let malo = opt("malo");
        if let Some(m) = &malo {
            if let Err(e) = MaloId::new(m) {
                c.csv(line, Some("malo"), format!("{m}: {e}"));
            } else if !seen_malo.insert(m.clone()) {
                c.csv(
                    line,
                    Some("malo"),
                    format!("MaLo {m} is used by another asset"),
                );
            }
        }
        let sr_id = opt("sr_id");
        if let Some(s) = &sr_id
            && let Err(e) = SrId::new(s)
        {
            c.csv(line, Some("sr_id"), format!("{s}: {e}"));
        }
        let tr_id = opt("tr_id");
        if let Some(t) = &tr_id
            && let Err(e) = TrId::new(t)
        {
            c.csv(line, Some("tr_id"), format!("{t}: {e}"));
        }
        let congestion_point = opt("congestion_point");
        if let Some(cp) = &congestion_point
            && !entity_address(cp)
        {
            c.csv(
                line,
                Some("congestion_point"),
                format!("{cp:?} is not a UFTP entity address (ean.<18 digits> or ea1.<yyyy-mm>.<domain>:<id>)"),
            );
        }
        if let (Some(id), Some(kind), Some(technical_unit), Some(owner), Some(rated_kw)) =
            (id, kind, tu, owner, rated)
        {
            p.assets.insert(
                id.clone(),
                Asset {
                    id,
                    kind,
                    technical_unit,
                    owner,
                    rated_kw,
                    energy_kwh: energy,
                    malo,
                    sr_id,
                    tr_id,
                    congestion_point,
                },
            );
        }
    }
}
