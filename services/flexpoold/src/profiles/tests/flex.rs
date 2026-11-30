//! The flexibility market's profiles: what flexpool reads must map back to the wire, what it
//! settles must be the umbrella's example byte for byte, and every offer it emits must pass
//! the umbrella's own checker when that checkout is present.

use std::path::PathBuf;
use std::process::Command;

use flexibility::baseline::dprognosis;
use flexibility::jiff::Timestamp;
use flexibility::{MeasurementPoint, Provenance, Rounding, Schedule, Series, Window, mw};
use serde_json::{Value, json};

use crate::market::offer::{self, Terms, Unit};
use crate::profiles::flex::{self, Baseline, Disposition};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The catalogue's test vector for the settlement example (`catalog.toml`).
pub(crate) const SETTLEMENT_DIGEST: &str =
    "sha256:d562cf9b2746a1e4ce52762045a20b46a865556708f0f0586f5c9972c22ae151";

/// An umbrella example, vendored from `contracts/profiles/`.
pub(crate) fn fixture(name: &str) -> Result<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures/profiles")
        .join(format!("{name}.example.json"));
    Ok(std::fs::read_to_string(path)?)
}

/// The examples' layout: two-space JSON and a final newline.
fn pretty(value: &impl serde::Serialize) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)? + "\n")
}

fn refused<T>(result: std::result::Result<T, flex::Error>) -> Result<String> {
    Ok(result.err().ok_or("unexpectedly accepted")?.field)
}

fn at() -> Result<Timestamp> {
    Ok("2026-11-30T10:00:00Z".parse()?)
}

/// UFTP 3.1 § 2.6's example, settled by `flexibility` from our side against the profile's
/// `flex-prognosis@1` example (10 MW in ISPs 69–73): 2 MW ordered down, actual 7–11 MW,
/// 36.00 EUR penalty by the contract.
pub(crate) fn our_settlement() -> Result<flex::FlexSettlement> {
    let order = flex::read_order(serde_json::from_str(&fixture("flex-order@1")?)?)?;
    let order = flex::wire_order(&order, at()?)?;
    let ordered = flexibility::uftp::ordered(&order, Rounding::HalfAwayFromZero)?;
    let grid = ordered.grid().clone();
    let (_, prognosis) =
        flex::read_prognosis(serde_json::from_str(&fixture("flex-prognosis@1")?)?)?;
    let planned = grid
        .numbers()
        .map(|n| {
            prognosis
                .iter()
                .find(|(i, _)| *i == n)
                .map(|(_, w)| flexibility::Power::from_watts(*w))
                .ok_or("the prognosis covers every ordered ISP")
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let who = Provenance::new("agr.example", "d-prognosis", grid.start());
    let base = dprognosis(
        &Schedule::new(Series::new(grid.clone(), planned)?, who),
        Window::new(grid.start(), grid.end())?,
    )?;
    let actual = Series::new(grid, vec![mw!(7), mw!(8), mw!(9), mw!(10), mw!(11)])?;
    let ours = flexibility::settle(&base, &actual, &ordered, MeasurementPoint::ConnectionPoint)?;
    let received: Value = serde_json::from_str(&fixture("flex-settlement@1")?)?;
    let market = flex::read_settlement(received)?.market;
    let meta = uftp::Metadata::new(
        market.sender.parse()?,
        market.recipient.parse()?,
        at()?,
        market.message_id.parse()?,
    );
    Ok(flex::settle(
        &meta,
        uftp::Currency::EUR,
        &order,
        &ours,
        "36.00".parse()?,
    )?)
}

/// 013-flex-market/SR-015: settled against the prognosis example, the settlement example
/// reproduces the published digest.
#[test]
fn the_settlement_example_recomputes_to_the_catalogue_digest() -> Result {
    let mut settlement = our_settlement()?;
    assert_eq!(
        settlement.settlement_digest.as_deref(),
        Some(SETTLEMENT_DIGEST)
    );
    assert_eq!(
        flex::digest(&settlement)?,
        SETTLEMENT_DIGEST,
        "the digest ignores its own field"
    );
    settlement.settlement_digest = None;
    assert_eq!(pretty(&settlement)?, fixture("flex-settlement@1")?);
    // Deficiency is a magnitude, delivery carries the order's sign.
    let isps = &settlement.isps;
    assert!(
        isps.iter()
            .all(|i| i.power_deficiency >= 0 && i.delivered_flex_power <= 0)
    );
    Ok(())
}

#[test]
fn received_documents_map_back_to_the_wire_and_again() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let wire = flex::wire_request(&doc, at()?)?;
    assert_eq!(flex::request(&wire)?, doc);
    assert_eq!(pretty(&flex::request(&wire)?)?, fixture("flex-request@1")?);

    let doc = flex::read_order(serde_json::from_str(&fixture("flex-order@1")?)?)?;
    assert_eq!(doc.baseline, Some(Baseline::Method("dprognosis@1".into())));
    let wire = flex::wire_order(&doc, at()?)?;
    assert_eq!(pretty(&flex::order(&wire)?)?, fixture("flex-order@1")?);
    assert_eq!(
        doc.isps.first().map(|i| i.power),
        Some(-2_000_000),
        "an order is unscaled"
    );
    Ok(())
}

#[test]
fn mappings_refuse_what_the_profiles_cannot_say() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let mut wire = flex::wire_request(&doc, at()?)?;
    wire.isps.first_mut().ok_or("no ISP")?.disposition = None;
    assert_eq!(refused(flex::request(&wire))?, "isps[0].disposition");
    let mut wire = flex::wire_request(&doc, at()?)?;
    wire.isps.get_mut(1).ok_or("no ISP")?.max_power = (1 << 53) + 1;
    assert_eq!(refused(flex::request(&wire))?, "isps[1].max_power");

    let doc = flex::read_order(serde_json::from_str(&fixture("flex-order@1")?)?)?;
    let mut wire = flex::wire_order(&doc, at()?)?;
    wire.d_prognosis_message_id = Some(uftp::MessageUuid::from_bytes([7; 16]));
    assert_eq!(refused(flex::order(&wire))?, "baseline", "never both");
    let mut wire = flex::wire_order(&doc, at()?)?;
    wire.order_reference = " padded".into();
    assert_eq!(refused(flex::order(&wire))?, "client_reference");

    let mut extra: Value = serde_json::from_str(&fixture("flex-request@1")?)?;
    extra["surprise"] = json!(1);
    assert_eq!(
        refused(flex::read_request(extra))?,
        "data",
        "the profile is closed"
    );
    let other: Value = serde_json::from_str(&fixture("flex-order@1")?)?;
    assert_eq!(refused(flex::read_request(other))?, "data");
    Ok(())
}

/// Two batteries behind the example's congestion point: 1 MW / 2 MWh and 0.5 MW / 1 MWh.
pub(crate) fn units() -> Vec<Unit> {
    vec![
        Unit {
            id: "bess-a".into(),
            rated_w: 2_000_000,
            energy_ws: 4_000_000 * 3600,
        },
        Unit {
            id: "bess-b".into(),
            rated_w: 1_000_000,
            energy_ws: 2_000_000 * 3600,
        },
    ]
}

pub(crate) fn terms() -> Terms {
    Terms {
        domain: "agr.example".into(),
        price_per_mwh: "120".parse().unwrap_or_default(),
        min_activation_factor: "0.5".parse().unwrap_or_default(),
    }
}

/// 013-flex-market/SR-004: the offer stays inside its band and the split adds up.
#[test]
fn an_offer_answers_the_request_inside_its_bands() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let request = flex::wire_request(&doc, at()?)?;
    let built = offer::build(&request, &units(), &terms(), at()?)?.map_err(|n| n.reason())?;
    let doc = flex::offer_document(&built.offer)?;
    assert_eq!(
        doc.flex_request.as_deref(),
        Some("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f")
    );
    assert_eq!(doc.market.recipient, "dso.example");
    assert_eq!(
        doc.market.conversation_id,
        Some("3f2b8c1e-4d5a-4b6c-9e7f-0a1b2c3d4e5f".into())
    );
    assert_eq!(doc.baseline, Some(Baseline::Method("dprognosis@1".into())));
    let [option] = doc.options.as_slice() else {
        return Err("one option".into());
    };
    // The request asks for 2 to 8 MW less consumption in ISPs 69–73. The pool can feed in
    // 3 MW but, half full, holds only 3 MWh: 51/64 of 3 MW for 1.25 h is the most that fits,
    // and 2.39 MW is still inside the band.
    assert_eq!(built.share, 51);
    assert_eq!(
        option.isps,
        [flex::PowerIsp {
            start: 69,
            duration: 5,
            power: -2_390_000
        }]
    );
    // 2.39 MW × 1.25 h = 2.9875 MWh at 120 EUR/MWh = 358.50 EUR.
    assert_eq!(
        (option.price.value.as_str(), option.price.scale),
        ("358.50", 2)
    );
    assert_eq!(option.min_activation_factor, "0.5");
    // The split adds up and every battery stays within its range.
    for isp in 69..=73 {
        let sum: i64 = built
            .split
            .iter()
            .filter_map(|(_, v)| v.iter().find(|(n, _)| *n == isp))
            .map(|(_, w)| w)
            .sum();
        assert_eq!(sum, -2_390_000, "ISP {isp}");
    }
    // The offer fits the request's bands, as `flexibility` reads them.
    let bands = flexibility::uftp::request(&request)?;
    let offered = flexibility::uftp::profile(&built.offer.header, &built.offer.options[0].isps)?;
    let misfits = bands.check(&offered)?;
    assert!(misfits.is_empty(), "{misfits:?}");
    Ok(())
}

#[test]
fn a_battery_that_would_run_empty_offers_the_share_that_fits() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let mut request = flex::wire_request(&doc, at()?)?;
    // Ask for less consumption all evening: 1 MW for 5 h drains a 1 MWh battery that starts half full.
    for i in &mut request.isps {
        if i.disposition == Some(uftp::AvailableRequested::Requested) {
            i.span = uftp::IspSpan::new(69, 20)?;
            i.min_power = -8_000_000;
            i.max_power = 0;
        }
    }
    request
        .isps
        .retain(|i| i.disposition == Some(uftp::AvailableRequested::Requested));
    let small = vec![Unit {
        id: "bess".into(),
        rated_w: 1_000_000,
        energy_ws: 1_000_000 * 3600,
    }];
    let built = offer::build(&request, &small, &terms(), at()?)?.map_err(|n| n.reason())?;
    // Half full, the battery has 0.5 MWh to give: 6/64 of 1 MW for 5 h is 0.469 MWh.
    assert_eq!(built.share, 6);
    assert_eq!(built.offer.options[0].isps[0].power, -93_000);
    let nothing = offer::build(&request, &[], &terms(), at()?)?;
    assert_eq!(nothing.err(), Some(offer::Nothing::NoUnits));
    Ok(())
}

/// 013-flex-market/SR-003: a requested band across zero is refused, naming the ISP.
#[test]
fn a_requested_band_has_one_direction() -> Result {
    let mut data: Value = serde_json::from_str(&fixture("flex-request@1")?)?;
    data["isps"][1]["max_power"] = 2_000_000.into();
    assert_eq!(refused(flex::read_request(data.clone()))?, "isps[1]");
    let mut wire = flex::wire_request(
        &flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?,
        at()?,
    )?;
    let isp = wire.isps.get_mut(1).ok_or("no ISP")?;
    isp.max_power = 2_000_000;
    assert_eq!(refused(flex::request(&wire))?, "isps[1]");
    Ok(())
}

/// 013-flex-market/SR-004: a share short of the band is not offered.
#[test]
fn a_share_below_the_band_is_not_offered() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let request = flex::wire_request(&doc, at()?)?;
    // 2 MW, half full with 1 MWh: at most 0.8 MW for 1.25 h, short of the 2 MW the DSO needs.
    let short = vec![Unit {
        id: "bess".into(),
        rated_w: 2_000_000,
        energy_ws: 2_000_000 * 3600,
    }];
    let built = offer::build(&request, &short, &terms(), at()?)?;
    assert_eq!(built.err(), Some(offer::Nothing::NoSplit));
    Ok(())
}

#[test]
fn a_request_isp_keeps_its_disposition() -> Result {
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    assert_eq!(
        doc.isps.get(1).map(|i| i.disposition),
        Some(Disposition::Requested)
    );
    Ok(())
}

/// Runs `uv run <umbrella>/contracts/check.py flex-offer@1` on an emitted offer. The umbrella
/// is a sibling checkout (`FLEXPOOL_UMBRELLA` overrides it); without it, or without `uv`, the
/// test says so and passes, because the tests above pin the same shapes.
#[test]
fn emitted_offers_pass_the_umbrella_checker() -> Result {
    let umbrella = std::env::var_os("FLEXPOOL_UMBRELLA").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../open-utility-stack"),
        PathBuf::from,
    );
    let check = umbrella.join("contracts/check.py");
    if !check.exists() || Command::new("uv").arg("--version").output().is_err() {
        eprintln!(
            "skipped: no umbrella checkout at {} or no uv",
            umbrella.display()
        );
        return Ok(());
    }
    let doc = flex::read_request(serde_json::from_str(&fixture("flex-request@1")?)?)?;
    let request = flex::wire_request(&doc, at()?)?;
    let dir = tempfile::tempdir()?;
    let mut files = Vec::new();
    let large = vec![Unit {
        id: "bess-large".into(),
        rated_w: 10_000_000,
        energy_ws: 40_000_000 * 3600,
    }];
    for (name, units) in [("full", units()), ("large", large)] {
        let built = offer::build(&request, &units, &terms(), at()?)?.map_err(|n| n.reason())?;
        let path = dir.path().join(format!("{name}.json"));
        std::fs::write(
            &path,
            serde_json::to_string(&flex::offer_document(&built.offer)?)?,
        )?;
        files.push(path);
    }
    let settlement = dir.path().join("settlement.json");
    std::fs::write(&settlement, serde_json::to_string(&our_settlement()?)?)?;
    // 013-flex-market/SR-015: a prognosis as flexpool sends it, idle all day.
    let example: Value = serde_json::from_str(&fixture("flex-prognosis@1")?)?;
    let (doc, _) = flex::read_prognosis(example)?;
    let ours =
        flex::prognosis_document(doc.market, 2, &(1..=96).map(|n| (n, 0)).collect::<Vec<_>>())?;
    let prognosis = dir.path().join("prognosis.json");
    std::fs::write(&prognosis, serde_json::to_string(&ours)?)?;
    // 013-flex-market/SR-017: a pending answer with its expected_by.
    let erasure = crate::profiles::erasure::read(serde_json::from_str(&fixture("erasure@1")?)?)?;
    let crate::profiles::erasure::Answer::Act(_, pending) = crate::profiles::erasure::answer(
        &erasure,
        "e-1",
        &[crate::profiles::erasure::Holding::Portfolio { asset: "a".into() }],
        "flexpool",
        at()?,
        flexibility::jiff::civil::Date::new(2026, 11, 30)?,
    )?
    else {
        return Err("a unit in the portfolio waits for a person".into());
    };
    let confirmation = dir.path().join("pending.json");
    std::fs::write(&confirmation, serde_json::to_string(&pending)?)?;
    for (profile, path) in files.iter().map(|f| ("flex-offer@1", f)).chain([
        ("flex-settlement@1", &settlement),
        ("flex-prognosis@1", &prognosis),
        ("erasure@1#Confirmation", &confirmation),
    ]) {
        let out = Command::new("uv")
            .arg("run")
            .arg(&check)
            .arg(profile)
            .arg(path)
            .output()?;
        assert!(
            out.status.success(),
            "{profile} {}: {}{}",
            path.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    Ok(())
}
