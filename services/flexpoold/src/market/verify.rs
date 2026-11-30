//! A received `flex-settlement@1`, recomputed before it is accepted.
//!
//! The grid operator settles an order with UFTP 3.1 § 2.6; flexpool settles the same order
//! with `flexibility::settle` from its own baseline (the D-Prognosis recorded with the offer)
//! and its own measurements, maps the result to the profile with the operator's message id
//! and penalty, and compares `settlement_digest`. Equal digests mean both sides computed the
//! same document. Otherwise it is a dispute that names what differs first:
//!
//! 1. the baseline method, when the settlement uses another one than the order names;
//! 2. the first ISP where baseline, actual or ordered power differ ([`Settlement::diff`] of
//!    ours against the settlement implied by the operator's own figures);
//! 3. the first ISP where the operator's delivered power or deficiency do not follow from its
//!    own figures, or the first money field that differs.
//!
//! A settlement flexpool cannot recompute (no measurement for an ISP, a counterfactual
//! baseline such as `mbma@1`, an order without our offer) is held as unverifiable, never
//! accepted on trust.
//!
//! [`Settlement::diff`]: flexibility::Settlement::diff

use flexibility::baseline::dprognosis;
use flexibility::{
    Difference, MeasurementPoint, Power, Provenance, Rounding, Schedule, Series, Window,
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::profiles::flex::{self, Baseline, FlexOrder, FlexSettlement};
use crate::profiles::profile::Error;

type Result<T> = std::result::Result<T, Error>;

/// The baselines flexpool can recompute today: its own D-Prognosis.
const OURS: &str = "dprognosis@1";

/// What flexpool concluded about a received settlement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(tag = "verdict", rename_all = "kebab-case")]
pub enum Verdict {
    /// Our recomputation gives the same document: the digests agree.
    Agreed {
        /// The agreed `settlement_digest`.
        digest: String,
    },
    /// The settlement differs from ours.
    Disputed {
        /// The first ISP that differs, where one does.
        isp: Option<u32>,
        /// The field that differs first.
        field: String,
        /// What differs, as a sentence.
        detail: String,
        /// Our digest, for the record.
        ours: Option<String>,
    },
    /// flexpool cannot recompute it; held, not accepted.
    Unverifiable {
        /// Why.
        reason: String,
    },
}

/// What flexpool knows of the order's ISPs, in UFTP's sign (positive is consumption), whole
/// watts, one value per ISP the order covers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    /// Our D-Prognosis per ISP, as recorded with the offer.
    pub baseline: Option<Vec<(u32, i64)>>,
    /// Measured power per ISP; `None` for an ISP without complete good values.
    pub actual: Vec<(u32, Option<i64>)>,
}

fn disputed(
    isp: Option<u32>,
    field: &str,
    detail: impl Into<String>,
    ours: Option<String>,
) -> Verdict {
    Verdict::Disputed {
        isp,
        field: field.into(),
        detail: detail.into(),
        ours,
    }
}

fn unverifiable(reason: impl Into<String>) -> Verdict {
    Verdict::Unverifiable {
        reason: reason.into(),
    }
}

fn series(grid: &flexibility::Grid, values: &[(u32, i64)]) -> Result<Series<Power>> {
    let per_isp: Vec<Power> = grid
        .numbers()
        .map(|isp| {
            values
                .iter()
                .find(|(n, _)| *n == isp)
                .map(|(_, w)| Power::from_watts(*w))
                .ok_or_else(|| Error::new("isps", format!("no value for ISP {isp}")))
        })
        .collect::<Result<_>>()?;
    Series::new(grid.clone(), per_isp).map_err(|e| Error::new("isps", e.to_string()))
}

fn settle_with(
    order: &uftp::FlexOrder,
    baseline: &[(u32, i64)],
    actual: &[(u32, i64)],
    who: &str,
) -> Result<flexibility::Settlement> {
    let e = |e: flexibility::Error| Error::new("settlement", e.to_string());
    let ordered = flexibility::uftp::ordered(order, Rounding::HalfAwayFromZero).map_err(e)?;
    let grid = ordered.grid().clone();
    let provenance = Provenance::new(who, "d-prognosis", grid.start());
    let base = dprognosis(
        &Schedule::new(series(&grid, baseline)?, provenance),
        Window::new(grid.start(), grid.end()).map_err(e)?,
    )
    .map_err(e)?;
    flexibility::settle(
        &base,
        &series(&grid, actual)?,
        &ordered,
        MeasurementPoint::ConnectionPoint,
    )
    .map_err(e)
}

fn method(baseline: Option<&Baseline>) -> Option<&str> {
    match baseline {
        Some(Baseline::Method(m)) => Some(m.as_str()),
        Some(Baseline::DPrognosis(_)) => Some(OURS),
        None => None,
    }
}

/// The settlement an honest grid operator sends for `order`: § 2.6 over `baseline` and
/// `actual`, with `penalty` from the contract and its digest set. The sandbox DSO sends it;
/// [`verify`] recomputes the same document.
///
/// # Errors
/// An order or input that does not map, or an ISP without a value.
pub fn honest(
    order: &FlexOrder,
    message_id: &str,
    baseline: &[(u32, i64)],
    actual: &[(u32, i64)],
    penalty: &str,
) -> Result<FlexSettlement> {
    let at = flexibility::jiff::Timestamp::UNIX_EPOCH;
    let wire = flex::wire_order(order, at)?;
    let ours = settle_with(&wire, baseline, actual, &order.market.recipient)?;
    let meta = uftp::Metadata::new(
        flex::parse("market.sender", &order.market.sender)?,
        flex::parse("market.recipient", &order.market.recipient)?,
        at,
        flex::parse("market.message_id", message_id)?,
    );
    let currency: uftp::Currency = flex::parse("price.currency", &order.price.currency)?;
    let penalty: uftp::Amount = flex::parse("penalty", penalty)?;
    let mut doc = flex::settle(&meta, currency, &wire, &ours, penalty)?;
    doc.settlement_digest = Some(flex::digest(&doc)?);
    Ok(doc)
}

/// The verdict on `received`, which settles `order`, from our `inputs`.
///
/// # Errors
/// A settlement for another order, day or congestion point, or a document that does not map.
pub fn verify(received: &FlexSettlement, order: &FlexOrder, inputs: &Inputs) -> Result<Verdict> {
    if received.client_reference != order.client_reference {
        return Err(Error::new(
            "client_reference",
            format!(
                "the settlement is for {:?}, not order {:?}",
                received.client_reference, order.client_reference
            ),
        ));
    }
    if received.market.congestion_point != order.market.congestion_point
        || received.market.period != order.market.period
    {
        return Err(Error::new(
            "market",
            "the settlement is for another day or congestion point than its order",
        ));
    }
    // Their own digest must be the digest of their own document.
    let theirs_digest = flex::digest(received)?;
    if let Some(stated) = &received.settlement_digest
        && *stated != theirs_digest
    {
        return Ok(disputed(
            None,
            "settlement_digest",
            format!("stated {stated}, but the document digests to {theirs_digest}"),
            None,
        ));
    }
    let settled_on = method(Some(&received.baseline)).unwrap_or(OURS);
    if let Some(ordered_on) = method(order.baseline.as_ref())
        && ordered_on != settled_on
    {
        return Ok(disputed(
            None,
            "baseline",
            format!("the order names {ordered_on}, the settlement uses {settled_on}"),
            None,
        ));
    }
    if settled_on != OURS {
        return Ok(unverifiable(format!(
            "flexpool recomputes only its own D-Prognosis (dprognosis@1), not {settled_on}"
        )));
    }
    let Some(baseline) = &inputs.baseline else {
        return Ok(unverifiable(
            "no D-Prognosis is recorded for this order: it does not answer an offer of ours",
        ));
    };
    let mut actual = Vec::with_capacity(inputs.actual.len());
    for (isp, w) in &inputs.actual {
        match w {
            Some(w) => actual.push((*isp, *w)),
            None => {
                return Ok(unverifiable(format!(
                    "ISP {isp} has no complete measurement"
                )));
            }
        }
    }

    let at = flexibility::jiff::Timestamp::UNIX_EPOCH;
    let wire = flex::wire_order(order, at)?;
    let ours = settle_with(&wire, baseline, &actual, &received.market.recipient)?;
    let meta = uftp::Metadata::new(
        flex::parse("market.sender", &received.market.sender)?,
        flex::parse("market.recipient", &received.market.recipient)?,
        at,
        flex::parse("market.message_id", &received.market.message_id)?,
    );
    let currency: uftp::Currency = flex::parse("price.currency", &received.price.currency)?;
    // The penalty is the contract's; § 2.6 does not compute it, so ours is theirs.
    let penalty: uftp::Amount = flex::parse("penalty", &received.penalty.value)?;
    let mut ours_doc = flex::settle(&meta, currency, &wire, &ours, penalty)?;
    ours_doc.contract_id.clone_from(&received.contract_id);
    ours_doc.settlement_digest = Some(flex::digest(&ours_doc)?);
    let ours_digest = ours_doc.settlement_digest.clone();
    if ours_digest.as_deref() == Some(theirs_digest.as_str()) {
        return Ok(Verdict::Agreed {
            digest: theirs_digest,
        });
    }

    // Their figures, settled by the same rule: where the inputs differ, `diff` names the ISP.
    let their = |f: fn(&flex::SettlementIsp) -> i64| -> Vec<(u32, i64)> {
        received
            .isps
            .iter()
            .flat_map(|i| (i.start..i.start + i.duration).map(move |n| (n, f(i))))
            .collect()
    };
    // The same provenance as ours: a baseline's digest covers who set it.
    if let Ok(implied) = settle_with(
        &wire,
        &their(|i| i.baseline_power),
        &their(|i| i.actual_power),
        &received.market.recipient,
    ) && let Some(d) = ours.diff(&implied)
    {
        let (isp, field) = match &d {
            Difference::Line { isp, field, .. } => (Some(isp.isp()), (*field).to_owned()),
            Difference::Input { name, .. } => (None, (*name).to_owned()),
            Difference::Method { .. } => (None, "baseline".to_owned()),
            _ => (None, "isps".to_owned()),
        };
        return Ok(disputed(isp, &field, d.to_string(), ours_digest));
    }
    for (a, b) in ours_doc.isps.iter().zip(&received.isps) {
        for (field, x, y) in [
            (
                "ordered_flex_power",
                a.ordered_flex_power,
                b.ordered_flex_power,
            ),
            (
                "delivered_flex_power",
                a.delivered_flex_power,
                b.delivered_flex_power,
            ),
            ("power_deficiency", a.power_deficiency, b.power_deficiency),
        ] {
            if x != y {
                return Ok(disputed(
                    Some(b.start),
                    field,
                    format!("ISP {}: {field} ours {x} W, theirs {y} W", b.start),
                    ours_digest,
                ));
            }
        }
    }
    if ours_doc.isps.len() != received.isps.len() {
        return Ok(disputed(
            None,
            "isps",
            "the settlement covers other ISPs than the order",
            ours_digest,
        ));
    }
    for (field, x, y) in [
        ("price", &ours_doc.price, &received.price),
        (
            "net_settlement",
            &ours_doc.net_settlement,
            &received.net_settlement,
        ),
    ] {
        if x != y {
            return Ok(disputed(
                None,
                field,
                format!(
                    "{field}: ours {} {}, theirs {} {}",
                    x.value, x.currency, y.value, y.currency
                ),
                ours_digest,
            ));
        }
    }
    Ok(disputed(
        None,
        "settlement_digest",
        format!(
            "ours {}, theirs {theirs_digest}",
            ours_digest.unwrap_or_default()
        ),
        None,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail loudly")]

    use super::*;
    use crate::profiles::tests::flex::{SETTLEMENT_DIGEST, fixture};

    fn order() -> FlexOrder {
        let mut o =
            flex::read_order(serde_json::from_str(&fixture("flex-order@1").unwrap()).unwrap())
                .unwrap();
        o.baseline = None;
        o
    }

    fn received() -> FlexSettlement {
        let mut s = flex::read_settlement(
            serde_json::from_str(&fixture("flex-settlement@1").unwrap()).unwrap(),
        )
        .unwrap();
        s.settlement_digest = Some(flex::digest(&s).unwrap());
        s
    }

    fn inputs(actual: [i64; 5]) -> Inputs {
        Inputs {
            baseline: Some((69..=73).map(|n| (n, 10_000_000)).collect()),
            actual: (69..=73).zip(actual).map(|(n, w)| (n, Some(w))).collect(),
        }
    }

    const METERED: [i64; 5] = [7_000_000, 8_000_000, 9_000_000, 10_000_000, 11_000_000];

    #[test]
    fn the_example_recomputes_to_the_catalogue_digest_and_is_agreed() {
        let v = verify(&received(), &order(), &inputs(METERED)).unwrap();
        assert_eq!(
            v,
            Verdict::Agreed {
                digest: SETTLEMENT_DIGEST.into()
            }
        );
    }

    #[test]
    /// 013-flex-market/SR-006: a differing settlement is disputed at its first ISP and field.
    fn a_different_meter_value_is_a_dispute_naming_its_isp() {
        let mut metered = METERED;
        metered[2] = 8_500_000;
        let Verdict::Disputed { isp, field, .. } =
            verify(&received(), &order(), &inputs(metered)).unwrap()
        else {
            panic!("not disputed")
        };
        assert_eq!((isp, field.as_str()), (Some(71), "actual"));
    }

    #[test]
    fn a_wrong_deficiency_or_price_is_a_dispute() {
        let mut wrong = received();
        wrong.isps[3].power_deficiency = 0;
        wrong.settlement_digest = Some(flex::digest(&wrong).unwrap());
        let Verdict::Disputed { isp, field, .. } =
            verify(&wrong, &order(), &inputs(METERED)).unwrap()
        else {
            panic!("not disputed")
        };
        assert_eq!((isp, field.as_str()), (Some(72), "power_deficiency"));

        let mut wrong = received();
        wrong.net_settlement.value = "154.00".into();
        wrong.settlement_digest = Some(flex::digest(&wrong).unwrap());
        let Verdict::Disputed { field, .. } = verify(&wrong, &order(), &inputs(METERED)).unwrap()
        else {
            panic!("not disputed")
        };
        assert_eq!(field, "net_settlement");

        let mut forged = received();
        forged.settlement_digest = Some(SETTLEMENT_DIGEST.replace('d', "e"));
        let Verdict::Disputed { field, .. } = verify(&forged, &order(), &inputs(METERED)).unwrap()
        else {
            panic!("not disputed")
        };
        assert_eq!(field, "settlement_digest");
    }

    #[test]
    /// 013-flex-market/SR-006: what cannot be recomputed is held, never accepted.
    fn what_cannot_be_recomputed_is_held_never_accepted() {
        // An order on mbma@1 settled on dprognosis@1 is disputed; one settled on mbma@1 is held,
        // since flexpool keeps no MBMA baseline to recompute it from.
        let mut mbma = order();
        mbma.baseline = Some(Baseline::Method("mbma@1".into()));
        let Verdict::Disputed { field, .. } = verify(&received(), &mbma, &inputs(METERED)).unwrap()
        else {
            panic!("not disputed")
        };
        assert_eq!(field, "baseline");
        let mut on_mbma = received();
        on_mbma.baseline = Baseline::Method("mbma@1".into());
        on_mbma.settlement_digest = Some(flex::digest(&on_mbma).unwrap());
        assert!(matches!(
            verify(&on_mbma, &mbma, &inputs(METERED)).unwrap(),
            Verdict::Unverifiable { .. }
        ));
        let mut gap = inputs(METERED);
        gap.actual[1].1 = None;
        assert!(matches!(
            verify(&received(), &order(), &gap).unwrap(),
            Verdict::Unverifiable { .. }
        ));
        let none = Inputs {
            baseline: None,
            ..inputs(METERED)
        };
        assert!(matches!(
            verify(&received(), &order(), &none).unwrap(),
            Verdict::Unverifiable { .. }
        ));
        let mut other = received();
        other.client_reference = "DSO-other".into();
        assert!(verify(&other, &order(), &inputs(METERED)).is_err());
    }
}
