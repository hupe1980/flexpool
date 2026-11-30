//! The flexibility market's documents, as the Open Utility Stack profiles them (umbrella
//! `contracts/`, handoff FX3). flexpool is the aggregator role: it emits `flex-offer@1` and
//! reads `flex-request@1`, `flex-order@1` and `flex-settlement@1`.
//!
//! `uftp` speaks the signed UFTP 3.1 wire and `flexibility` settles; neither knows the
//! profiles (umbrella D-018), so the mapping lives here, once, in both directions. It is the
//! same mapping as the DSO role's (fms), so both sides build byte-identical documents:
//!
//! | UFTP | Profile |
//! |---|---|
//! | `FlexHeader` | `market`: congestion point, `period {date, zone}`, ISP length, domains, message id; `conversation_id` only when it is not the message's own |
//! | `IspSpan` | `start`, `duration` (ISPs 1–1500); powers in whole watts within ±2^53 |
//! | `FlexRequestISP.Disposition` | `requested` / `available`; an ISP without one is refused |
//! | `Amount` + `Currency` | `Money`: the decimal as written, `scale` its fraction digits; `ActivationFactor` a decimal string |
//! | `D-PrognosisMessageID` / `BaselineReference` | `baseline {d_prognosis}` or `{method}`, never both |
//! | `OrderReference` | `client_reference` |
//! | `PowerDeficiency` (signed like the order, uftp SS-25) | `power_deficiency`, a magnitude |
//!
//! An order is unscaled, as on the wire; the activation factor applies once, at settlement, to
//! power (rounded half away from zero) and price. `settlement_digest` is the `common/digest.md`
//! digest of the document without that field. The module returns and reads documents only;
//! the event catalogue ([`crate::events`]) puts them in CloudEvents.

use std::fmt;

use flexibility::jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

pub use crate::profiles::profile::Error;

type Result<T> = std::result::Result<T, Error>;

/// The largest power whose digest form is exact (`common/digest.md`).
pub const MAX_WATTS: i64 = 1 << 53;

// ---------------------------------------------------------------------------------------
// The documents
// ---------------------------------------------------------------------------------------

/// `common/flex#/$defs/Market`: the UFTP header context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Market {
    /// The congestion point's entity address.
    pub congestion_point: String,
    /// The day, in the zone its ISPs are counted in.
    pub period: ZonedDate,
    /// The ISP length, `PT15M`.
    pub isp_duration: String,
    /// The sender's UFTP domain.
    pub sender: String,
    /// The recipient's UFTP domain.
    pub recipient: String,
    /// The UFTP message id.
    pub message_id: String,
    /// UFTP's ConversationID, when it is not the message's own: the request's for an answer.
    /// Absent for an unsolicited message, which UFTP puts in a conversation of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
}

/// `common/time#/$defs/ZonedDate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZonedDate {
    /// `YYYY-MM-DD`.
    pub date: String,
    /// The IANA zone.
    pub zone: String,
}

/// `common/money#/$defs/Money`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Money {
    /// ISO 4217.
    pub currency: String,
    /// The decimal as written, never a JSON number.
    pub value: String,
    /// Its fraction digits.
    pub scale: u32,
}

/// `common/flex#/$defs/Baseline`: exactly one of the two.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Baseline {
    /// A D-Prognosis message.
    DPrognosis(String),
    /// A `flexibility` method id such as `mbma@1`.
    Method(String),
}

/// `common/flex#/$defs/PowerIsp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PowerIsp {
    /// The first ISP, from 1.
    pub start: u32,
    /// The number of ISPs.
    pub duration: u32,
    /// Whole watts; positive is consumption.
    pub power: i64,
}

/// One ISP element of a `flex-request@1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestIsp {
    /// The first ISP.
    pub start: u32,
    /// The number of ISPs.
    pub duration: u32,
    /// `requested` or `available`.
    pub disposition: Disposition,
    /// The lower bound in watts.
    pub min_power: i64,
    /// The upper bound in watts.
    pub max_power: i64,
}

/// Whether a request ISP needs a deviation or only has room for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    /// Power must end up in the range.
    Requested,
    /// Power may move within it.
    Available,
}

/// `flex-request@1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlexRequest {
    /// `flex-request@1`.
    pub profile: String,
    /// The header context.
    pub market: Market,
    /// The contract, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// Incremented with every revision.
    pub revision: u64,
    /// Until when the request holds, UTC.
    pub expiration: String,
    /// The service requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_type: Option<String>,
    /// The power range per ISP.
    pub isps: Vec<RequestIsp>,
}

/// One priced option of a `flex-offer@1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferOption {
    /// Quoted back in an order.
    pub option_reference: String,
    /// The price of the whole option.
    pub price: Money,
    /// The smallest share that may be ordered, a decimal string.
    pub min_activation_factor: String,
    /// The offered flex power per ISP.
    pub isps: Vec<PowerIsp>,
}

/// `flex-offer@1`, read from an aggregator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlexOffer {
    /// `flex-offer@1`.
    pub profile: String,
    /// The header context.
    pub market: Market,
    /// The contract, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// Extensions FMS does not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extensions: Option<Map<String, Value>>,
    /// Until when the offer holds, UTC.
    pub expiration: String,
    /// Whether no request preceded it.
    pub unsolicited: bool,
    /// The request this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex_request: Option<String>,
    /// How the deviation is measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    /// At most one of them may be ordered.
    pub options: Vec<OfferOption>,
}

/// `flex-order@1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlexOrder {
    /// `flex-order@1`.
    pub profile: String,
    /// The header context.
    pub market: Market,
    /// The contract, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// UFTP's OrderReference, quoted again in settlement.
    pub client_reference: String,
    /// Whether no offer preceded it.
    pub unsolicited: bool,
    /// The offer this orders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flex_offer: Option<String>,
    /// The chosen option.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_reference: Option<String>,
    /// The share ordered, a decimal string.
    pub activation_factor: String,
    /// The service ordered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_type: Option<String>,
    /// How the deviation is measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    /// The order's price.
    pub price: Money,
    /// The option's power per ISP, unscaled; settlement applies the activation factor.
    pub isps: Vec<PowerIsp>,
}

/// One settled ISP element of a `flex-settlement@1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementIsp {
    /// The first ISP.
    pub start: u32,
    /// The number of ISPs.
    pub duration: u32,
    /// Watts, positive is consumption.
    pub baseline_power: i64,
    /// Signed like the order.
    pub ordered_flex_power: i64,
    /// Watts, positive is consumption.
    pub actual_power: i64,
    /// Signed like the order, never beyond it.
    pub delivered_flex_power: i64,
    /// A non-negative magnitude.
    pub power_deficiency: i64,
}

/// `flex-settlement@1`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlexSettlement {
    /// `flex-settlement@1`.
    pub profile: String,
    /// The header context.
    pub market: Market,
    /// The contract, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// The order's `client_reference`.
    pub client_reference: String,
    /// How the deviation was measured.
    pub baseline: Baseline,
    /// The order's price × its activation factor.
    pub price: Money,
    /// Deducted for the deficiency.
    pub penalty: Money,
    /// Price minus penalty.
    pub net_settlement: Money,
    /// The digest of this document without this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement_digest: Option<String>,
    /// Per ISP.
    pub isps: Vec<SettlementIsp>,
}

// ---------------------------------------------------------------------------------------
// UFTP → profile
// ---------------------------------------------------------------------------------------

fn market(header: &uftp::FlexHeader, meta: &uftp::Metadata) -> Market {
    Market {
        congestion_point: header.congestion_point.as_str().to_owned(),
        period: ZonedDate {
            date: header.period.to_string(),
            zone: header.time_zone.as_str().to_owned(),
        },
        isp_duration: header.isp_duration.to_string(),
        sender: meta.sender_domain.as_str().to_owned(),
        recipient: meta.recipient_domain.as_str().to_owned(),
        message_id: meta.message_id.to_string(),
        conversation_id: (meta.conversation_id != meta.message_id)
            .then(|| meta.conversation_id.to_string()),
    }
}

fn watts(value: i64, field: impl FnOnce() -> String) -> Result<i64> {
    if value.unsigned_abs() > MAX_WATTS.unsigned_abs() {
        return Err(Error::new(
            field(),
            format!("{value} W is beyond ±2^53, where the digest form stops being exact"),
        ));
    }
    Ok(value)
}

fn span(span: uftp::IspSpan, field: impl Fn() -> String) -> Result<(u32, u32)> {
    let ok = |n: u32| (1..=1500).contains(&n);
    if !ok(span.start()) || !ok(span.duration()) {
        return Err(Error::new(
            field(),
            format!(
                "ISP {} for {} is outside the profile's 1–1500",
                span.start(),
                span.duration()
            ),
        ));
    }
    Ok((span.start(), span.duration()))
}

fn money(amount: uftp::Amount, currency: uftp::Currency) -> Money {
    let value = amount.value();
    Money {
        currency: currency.as_str().to_owned(),
        value: value.to_string(),
        scale: value.scale(),
    }
}

fn baseline(
    d_prognosis: Option<&uftp::MessageUuid>,
    reference: Option<&str>,
) -> Result<Option<Baseline>> {
    match (d_prognosis, reference) {
        (Some(_), Some(_)) => Err(Error::new(
            "baseline",
            "both a D-Prognosis and a BaselineReference are named; the profile takes one",
        )),
        (Some(id), None) => Ok(Some(Baseline::DPrognosis(id.to_string()))),
        (None, Some(r)) => match flexibility::uftp::method_of(r) {
            Some(method) => Ok(Some(Baseline::Method(method.as_str().to_owned()))),
            None => Err(Error::new(
                "baseline",
                format!("BaselineReference {r:?} is not a flexibility method id such as mbma@1"),
            )),
        },
        (None, None) => Ok(None),
    }
}

fn client_reference(value: &str) -> Result<String> {
    let printable = |c: char| (' '..='~').contains(&c);
    let ok = (1..=128).contains(&value.len())
        && value.chars().all(printable)
        && !value.starts_with(' ')
        && !value.ends_with(' ');
    if !ok {
        return Err(Error::new(
            "client_reference",
            format!(
                "OrderReference {value:?} is not 1–128 printable ASCII characters without a space at either end"
            ),
        ));
    }
    Ok(value.to_owned())
}

fn isps(elements: &[uftp::PowerIsp]) -> Result<Vec<PowerIsp>> {
    elements
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (start, duration) = span(e.span, || format!("isps[{i}]"))?;
            Ok(PowerIsp {
                start,
                duration,
                power: watts(e.power, || format!("isps[{i}].power"))?,
            })
        })
        .collect()
}

/// A UFTP FlexRequest as `flex-request@1`.
///
/// # Errors
/// An ISP without a disposition (the profile requires one), a requested ISP whose band points
/// both ways, a revision below 1, a power beyond ±2^53 or an ISP outside 1–1500.
pub fn request(request: &uftp::FlexRequest) -> Result<FlexRequest> {
    let revision = u64::try_from(request.revision)
        .ok()
        .filter(|r| *r >= 1)
        .ok_or_else(|| {
            Error::new(
                "revision",
                format!("revision {} is below 1", request.revision),
            )
        })?;
    let isps = request
        .isps
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (start, duration) = span(e.span, || format!("isps[{i}]"))?;
            let disposition = match e.disposition {
                Some(uftp::AvailableRequested::Requested) => Disposition::Requested,
                Some(uftp::AvailableRequested::Available) => Disposition::Available,
                None => return Err(Error::new(format!("isps[{i}].disposition"), "the ISP states no disposition; the profile requires requested or available")),
            };
            Ok(RequestIsp {
                start,
                duration,
                disposition,
                min_power: watts(e.min_power, || format!("isps[{i}].min_power"))?,
                max_power: watts(e.max_power, || format!("isps[{i}].max_power"))?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    one_direction(&isps)?;
    Ok(FlexRequest {
        profile: "flex-request@1".into(),
        market: market(&request.header, &request.header.meta),
        contract_id: request.contract_id.clone(),
        revision,
        expiration: request.expiration.to_string(),
        service_type: request.service_type.clone(),
        isps,
    })
}

/// A UFTP FlexOrder as `flex-order@1`: the option's power and price, unscaled, exactly as on
/// the wire. The activation factor applies once, at settlement ([`settle`], [`settlement`]).
///
/// # Errors
/// An OrderReference that is not a client reference, a baseline named twice or not as a
/// method id, a power beyond ±2^53 or an ISP outside 1–1500.
pub fn order(order: &uftp::FlexOrder) -> Result<FlexOrder> {
    let factor = order.activation_factor.value();
    Ok(FlexOrder {
        profile: "flex-order@1".into(),
        market: market(&order.header, &order.header.meta),
        contract_id: order.contract_id.clone(),
        client_reference: client_reference(&order.order_reference)?,
        unsolicited: order.unsolicited.unwrap_or(false),
        flex_offer: order.flex_offer_message_id.map(|id| id.to_string()),
        option_reference: order.option_reference.clone(),
        activation_factor: factor.normalize().to_string(),
        service_type: order.service_type.clone(),
        baseline: baseline(
            order.d_prognosis_message_id.as_ref(),
            order.baseline_reference.as_deref(),
        )?,
        price: money(order.price, order.currency),
        isps: isps(&order.isps)?,
    })
}

/// One FlexOrderSettlement item of a FlexSettlement message as `flex-settlement@1`, with its
/// `settlement_digest`. `meta` is the FlexSettlement message's, `order` the order it settles:
/// the item carries neither the zone nor the ISP length.
///
/// # Errors
/// An item for another order, day or congestion point, no baseline or one named twice, a
/// power beyond ±2^53, a negative penalty or an ISP outside 1–1500.
pub fn settlement(
    meta: &uftp::Metadata,
    currency: uftp::Currency,
    order: &uftp::FlexOrder,
    item: &uftp::FlexOrderSettlement,
) -> Result<FlexSettlement> {
    if item.order_reference.as_deref() != Some(order.order_reference.as_str()) {
        return Err(Error::new(
            "client_reference",
            format!(
                "the item settles {:?}, not order {:?}",
                item.order_reference, order.order_reference
            ),
        ));
    }
    if item.period != order.header.period || item.congestion_point != order.header.congestion_point
    {
        return Err(Error::new(
            "market",
            "the item is for another day or congestion point than its order",
        ));
    }
    if item.penalty.value().is_sign_negative() {
        return Err(Error::new(
            "penalty",
            "a penalty is deducted, so it is zero or positive",
        ));
    }
    let isps = item
        .isps
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let (start, duration) = span(e.span, || format!("isps[{i}]"))?;
            let w = |v: i64, name: &str| watts(v, || format!("isps[{i}].{name}"));
            Ok(SettlementIsp {
                start,
                duration,
                baseline_power: w(e.baseline_power, "baseline_power")?,
                ordered_flex_power: w(e.ordered_flex_power, "ordered_flex_power")?,
                actual_power: w(e.actual_power, "actual_power")?,
                delivered_flex_power: w(e.delivered_flex_power, "delivered_flex_power")?,
                // uftp reads the deficiency with the order's sign (SS-25); the profile fixes a magnitude.
                power_deficiency: w(e.power_deficiency.saturating_abs(), "power_deficiency")?,
            })
        })
        .collect::<Result<_>>()?;
    let baseline = baseline(
        item.d_prognosis_message_id.as_ref(),
        item.baseline_reference.as_deref(),
    )?
    .ok_or_else(|| {
        Error::new(
            "baseline",
            "the settlement names neither a D-Prognosis nor a method",
        )
    })?;
    let mut doc = FlexSettlement {
        profile: "flex-settlement@1".into(),
        market: Market {
            message_id: meta.message_id.to_string(),
            sender: meta.sender_domain.as_str().to_owned(),
            recipient: meta.recipient_domain.as_str().to_owned(),
            ..market(&order.header, meta)
        },
        contract_id: item.contract_id.clone(),
        client_reference: client_reference(&order.order_reference)?,
        baseline,
        price: money(item.price, currency),
        penalty: money(item.penalty, currency),
        net_settlement: money(item.net_settlement, currency),
        settlement_digest: None,
        isps,
    };
    doc.settlement_digest = Some(digest(&doc)?);
    Ok(doc)
}

/// Our own settlement of `order` as `flex-settlement@1`: the FlexOrderSettlement item
/// `flexibility` builds from it, with `penalty` deducted, mapped by [`settlement`]. The other
/// side recomputes the same document from its own settlement and compares the digest.
///
/// # Errors
/// As `flexibility::uftp::settlement` and [`settlement`].
pub fn settle(
    meta: &uftp::Metadata,
    currency: uftp::Currency,
    order: &uftp::FlexOrder,
    ours: &flexibility::Settlement,
    penalty: uftp::Amount,
) -> Result<FlexSettlement> {
    let item = flexibility::uftp::settlement(order, ours, flexibility::uftp::FlexSign::AsOrdered)
        .map_err(|e| Error::new("isps", e.to_string()))?;
    let item = item
        .with_penalty(penalty)
        .map_err(|e| Error::new("penalty", e.to_string()))?;
    settlement(meta, currency, order, &item)
}

// ---------------------------------------------------------------------------------------
// profile → UFTP
// ---------------------------------------------------------------------------------------

/// `value` parsed as `T`, or an error naming `field`.
pub(crate) fn parse<T: std::str::FromStr>(field: &str, value: &str) -> Result<T>
where
    T::Err: fmt::Display,
{
    value
        .parse()
        .map_err(|e: T::Err| Error::new(field, e.to_string()))
}

fn amount(field: &str, money: &Money) -> Result<uftp::Amount> {
    let digits = money.value.split_once('.').map_or(0, |(_, f)| f.len());
    if u32::try_from(digits).ok() != Some(money.scale) {
        return Err(Error::new(
            field,
            format!(
                "{} has {digits} fraction digits, not scale {}",
                money.value, money.scale
            ),
        ));
    }
    parse(field, &money.value)
}

/// The UFTP header `market` describes, created at `timestamp`; the conversation is the stated
/// one, else `conversation`, else the message's own.
fn wire_header(
    m: &Market,
    timestamp: Timestamp,
    conversation: Option<uftp::MessageUuid>,
) -> Result<uftp::FlexHeader> {
    let message_id: uftp::MessageUuid = parse("market.message_id", &m.message_id)?;
    let mut meta = uftp::Metadata::new(
        parse("market.sender", &m.sender)?,
        parse("market.recipient", &m.recipient)?,
        timestamp,
        message_id,
    );
    let stated = m
        .conversation_id
        .as_deref()
        .map(|c| parse("market.conversation_id", c))
        .transpose()?;
    if let Some(c) = stated.or(conversation) {
        meta = meta.in_conversation(c);
    }
    Ok(uftp::FlexHeader::new(
        meta,
        parse("market.period.zone", &m.period.zone)?,
        parse("market.period.date", &m.period.date)?,
        parse("market.congestion_point", &m.congestion_point)?,
    )
    .with_isp_duration(parse("market.isp_duration", &m.isp_duration)?))
}

/// The `flex-order@1` document an event carries.
///
/// # Errors
/// Data that is not a `flex-order@1`.
pub fn read_order(data: Value) -> Result<FlexOrder> {
    let doc: FlexOrder =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if doc.profile != "flex-order@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-order@1", doc.profile),
        ));
    }
    Ok(doc)
}

/// A `flex-order@1` back as the UFTP FlexOrder it maps, created at `timestamp`, so it can be
/// settled. [`order`] of the result gives `doc` again.
///
/// # Errors
/// A field that does not parse, or a broken UFTP rule.
pub fn wire_order(doc: &FlexOrder, timestamp: Timestamp) -> Result<uftp::FlexOrder> {
    let isps = doc
        .isps
        .iter()
        .enumerate()
        .map(|(j, e)| {
            let span = uftp::IspSpan::new(e.start, e.duration)
                .map_err(|r| Error::new(format!("isps[{j}]"), r.to_string()))?;
            Ok(uftp::PowerIsp {
                span,
                power: watts(e.power, || format!("isps[{j}].power"))?,
            })
        })
        .collect::<Result<_>>()?;
    let (d_prognosis_message_id, baseline_reference) = match &doc.baseline {
        Some(Baseline::DPrognosis(id)) => (Some(parse("baseline.d_prognosis", id)?), None),
        Some(Baseline::Method(m)) => (None, Some(m.clone())),
        None => (None, None),
    };
    let order = uftp::FlexOrder {
        header: wire_header(&doc.market, timestamp, None)?,
        isps,
        unsolicited: Some(doc.unsolicited),
        flex_offer_message_id: doc
            .flex_offer
            .as_deref()
            .map(|id| parse("flex_offer", id))
            .transpose()?,
        service_type: doc.service_type.clone(),
        contract_id: doc.contract_id.clone(),
        d_prognosis_message_id,
        baseline_reference,
        price: amount("price", &doc.price)?,
        currency: parse("price.currency", &doc.price.currency)?,
        order_reference: doc.client_reference.clone(),
        option_reference: doc.option_reference.clone(),
        activation_factor: parse("activation_factor", &doc.activation_factor)?,
    };
    uftp::Message::from(order.clone())
        .validate()
        .map_err(|r| Error::new("order", r.to_string()))?;
    Ok(order)
}

/// A `flex-offer@1` as the UFTP FlexOffer FMS's market logic answers. The profile carries no
/// creation time: `timestamp` is the event's `time`. The conversation is the offer's
/// `market.conversation_id`, else `conversation` (the request it answers), else the offer's
/// own id, as UFTP puts an unsolicited message in a conversation of its own. The result has
/// passed uftp's UFTP rules (`Message::validate`).
///
/// # Errors
/// Another profile, a field that does not parse, options in different currencies, a scale
/// that does not match its value, or a broken UFTP rule.
pub fn offer(
    doc: &FlexOffer,
    timestamp: Timestamp,
    conversation: Option<uftp::MessageUuid>,
) -> Result<uftp::FlexOffer> {
    if doc.profile != "flex-offer@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-offer@1", doc.profile),
        ));
    }
    let header = wire_header(&doc.market, timestamp, conversation)?;
    let [first, ..] = doc.options.as_slice() else {
        return Err(Error::new("options", "an offer has at least one option"));
    };
    let currency: uftp::Currency = parse("options[0].price.currency", &first.price.currency)?;
    let options = doc
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let at = |f: &str| format!("options[{i}].{f}");
            if parse::<uftp::Currency>(&at("price.currency"), &o.price.currency)? != currency {
                return Err(Error::new(
                    at("price.currency"),
                    "UFTP prices every option of an offer in one currency",
                ));
            }
            let isps = o
                .isps
                .iter()
                .enumerate()
                .map(|(j, e)| {
                    let span = uftp::IspSpan::new(e.start, e.duration)
                        .map_err(|r| Error::new(at(&format!("isps[{j}]")), r.to_string()))?;
                    Ok(uftp::PowerIsp {
                        span,
                        power: watts(e.power, || at(&format!("isps[{j}].power")))?,
                    })
                })
                .collect::<Result<_>>()?;
            Ok(uftp::OfferOption {
                option_reference: o.option_reference.clone(),
                price: amount(&at("price"), &o.price)?,
                min_activation_factor: parse(
                    &at("min_activation_factor"),
                    &o.min_activation_factor,
                )?,
                isps,
            })
        })
        .collect::<Result<_>>()?;
    let (d_prognosis_message_id, baseline_reference) = match &doc.baseline {
        Some(Baseline::DPrognosis(id)) => (Some(parse("baseline.d_prognosis", id)?), None),
        Some(Baseline::Method(m)) => (None, Some(m.clone())),
        None => (None, None),
    };
    let offer = uftp::FlexOffer {
        header,
        expiration: parse("expiration", &doc.expiration)?,
        unsolicited: Some(doc.unsolicited),
        flex_request_message_id: doc
            .flex_request
            .as_deref()
            .map(|id| parse("flex_request", id))
            .transpose()?,
        contract_id: doc.contract_id.clone(),
        d_prognosis_message_id,
        baseline_reference,
        currency,
        options,
    };
    uftp::Message::from(offer.clone())
        .validate()
        .map_err(|r| Error::new("offer", r.to_string()))?;
    Ok(offer)
}

// ---------------------------------------------------------------------------------------
// Digest and CloudEvents
// ---------------------------------------------------------------------------------------

/// RFC 8785 for the documents the profiles hold: strings, integers within ±2^53, booleans.
fn jcs(value: &Value, out: &mut String) -> Result<()> {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => out.push_str(&value.to_string()),
        Value::Number(n) => match n.as_i64() {
            Some(i) if i.unsigned_abs() <= MAX_WATTS.unsigned_abs() => out.push_str(&i.to_string()),
            _ => {
                return Err(Error::new(
                    "digest",
                    format!("{n} has no exact canonical form: integers within ±2^53 only"),
                ));
            }
        },
        Value::Array(items) => {
            out.push('[');
            for (i, v) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                jcs(v, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                jcs(&map[k], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// The `common/digest.md` digest of a document: `sha256:` and the hex SHA-256 of its RFC 8785
/// form. For a settlement, the document without its `settlement_digest`.
///
/// # Errors
/// A number that is not an integer within ±2^53.
pub fn digest(document: &impl Serialize) -> Result<String> {
    let mut value =
        serde_json::to_value(document).map_err(|e| Error::new("digest", e.to_string()))?;
    if let Value::Object(map) = &mut value
        && map.get("profile").and_then(Value::as_str) == Some("flex-settlement@1")
    {
        map.remove("settlement_digest");
    }
    let mut text = String::new();
    jcs(&value, &mut text)?;
    let hash = Sha256::digest(text.as_bytes());
    Ok(format!(
        "sha256:{}",
        hash.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

/// The `flex-offer@1` document an aggregator's event carries. Selecting the event by its
/// `dataschema` is fmsd's (CE-3).
///
/// # Errors
/// Data that is not a `flex-offer@1`.
pub fn read_offer(data: Value) -> Result<FlexOffer> {
    let doc: FlexOffer =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if doc.profile != "flex-offer@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-offer@1", doc.profile),
        ));
    }
    Ok(doc)
}

/// The `flex-request@1` document an event carries.
///
/// # Errors
/// Data that is not a `flex-request@1`, or a requested ISP whose band points both ways.
pub fn read_request(data: Value) -> Result<FlexRequest> {
    let doc: FlexRequest =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if doc.profile != "flex-request@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-request@1", doc.profile),
        ));
    }
    one_direction(&doc.isps)?;
    Ok(doc)
}

/// A requested ISP asks for a deviation in one direction (UFTP 3.1 § 3.8.2): `max_power` ≤ 0,
/// less consumption, or `min_power` ≥ 0, more. A band across zero is refused, never guessed.
fn one_direction(isps: &[RequestIsp]) -> Result<()> {
    for (i, e) in isps.iter().enumerate() {
        if e.disposition == Disposition::Requested && e.min_power < 0 && e.max_power > 0 {
            return Err(Error::new(
                format!("isps[{i}]"),
                format!(
                    "a requested band of {} to {} W points both ways; the profile asks for one direction",
                    e.min_power, e.max_power
                ),
            ));
        }
    }
    Ok(())
}

/// The `flex-settlement@1` document an event carries.
///
/// # Errors
/// Data that is not a `flex-settlement@1`.
pub fn read_settlement(data: Value) -> Result<FlexSettlement> {
    let doc: FlexSettlement =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if doc.profile != "flex-settlement@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-settlement@1", doc.profile),
        ));
    }
    Ok(doc)
}

/// A `flex-request@1` back as the UFTP FlexRequest it maps, created at `timestamp`, so
/// `flexibility` can read its bands. [`request`] of the result gives `doc` again.
///
/// # Errors
/// A field that does not parse, or a broken UFTP rule.
pub fn wire_request(doc: &FlexRequest, timestamp: Timestamp) -> Result<uftp::FlexRequest> {
    let isps = doc
        .isps
        .iter()
        .enumerate()
        .map(|(j, e)| {
            let span = uftp::IspSpan::new(e.start, e.duration)
                .map_err(|r| Error::new(format!("isps[{j}]"), r.to_string()))?;
            let (min, max) = (
                watts(e.min_power, || format!("isps[{j}].min_power"))?,
                watts(e.max_power, || format!("isps[{j}].max_power"))?,
            );
            Ok(match e.disposition {
                Disposition::Requested => uftp::FlexRequestIsp::requested(span, min, max),
                Disposition::Available => uftp::FlexRequestIsp::available(span, min, max),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut request = uftp::FlexRequest::new(
        wire_header(&doc.market, timestamp, None)?,
        parse("expiration", &doc.expiration)?,
        isps,
    );
    request.revision = i64::try_from(doc.revision)
        .map_err(|_| Error::new("revision", "beyond the wire's range"))?;
    request.contract_id.clone_from(&doc.contract_id);
    request.service_type.clone_from(&doc.service_type);
    Ok(request)
}

/// Our UFTP FlexOffer as `flex-offer@1`. The offer's creation time is not in the document: it
/// is the event's `time`. `extensions` stays empty.
///
/// # Errors
/// A baseline named twice or not as a method id, a power beyond ±2^53 or an ISP outside 1–1500.
pub fn offer_document(offer: &uftp::FlexOffer) -> Result<FlexOffer> {
    let options = offer
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            Ok(OfferOption {
                option_reference: o.option_reference.clone(),
                price: money(o.price, offer.currency),
                min_activation_factor: o.min_activation_factor.value().normalize().to_string(),
                isps: isps(&o.isps)
                    .map_err(|e| Error::new(format!("options[{i}].{}", e.field), e.message))?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(FlexOffer {
        profile: "flex-offer@1".into(),
        market: market(&offer.header, &offer.header.meta),
        contract_id: offer.contract_id.clone(),
        extensions: None,
        expiration: offer.expiration.to_string(),
        unsolicited: offer.unsolicited.unwrap_or(false),
        flex_request: offer.flex_request_message_id.map(|id| id.to_string()),
        baseline: baseline(
            offer.d_prognosis_message_id.as_ref(),
            offer.baseline_reference.as_deref(),
        )?,
        options,
    })
}

/// `flex-prognosis@1`: our D-Prognosis, the power the pool is expected at one congestion point
/// for a whole day, per ISP from 1 without a gap. The baseline a `dprognosis@1` settlement
/// measures against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlexPrognosis {
    /// `flex-prognosis@1`.
    pub profile: String,
    /// The header context.
    pub market: Market,
    /// Counts up from 1 per congestion point and day.
    pub revision: u64,
    /// The expected power, whole watts, positive is consumption.
    pub isps: Vec<PowerIsp>,
}

/// The ISPs of `date` in `zone`: 92, 96 or 100 quarter hours.
///
/// # Errors
/// A date or zone that does not parse, or an ISP length other than `PT15M`.
pub fn isps_of_day(period: &ZonedDate, isp_duration: &str) -> Result<u32> {
    if isp_duration != "PT15M" {
        return Err(Error::new(
            "market.isp_duration",
            format!("{isp_duration:?}: flexpool plans in 15-minute ISPs"),
        ));
    }
    let date: flexibility::jiff::civil::Date = parse("market.period.date", &period.date)?;
    let zone = flexibility::jiff::tz::TimeZone::get(&period.zone)
        .map_err(|e| Error::new("market.period.zone", e.to_string()))?;
    let grid = flexibility::Grid::day(date, &zone, flexibility::IspDuration::FIFTEEN_MINUTES)
        .map_err(|e| Error::new("market.period", e.to_string()))?;
    Ok(grid.count())
}

/// The `flex-prognosis@1` for `market` from `per_isp` (ISP, watts): every ISP of the day from 1,
/// equal neighbours merged into one span.
///
/// # Errors
/// An ISP missing, repeated or beyond the day, a power beyond ±2^53, or a day that does not
/// parse.
pub fn prognosis_document(
    market: Market,
    revision: u64,
    per_isp: &[(u32, i64)],
) -> Result<FlexPrognosis> {
    let day = isps_of_day(&market.period, &market.isp_duration)?;
    if revision < 1 {
        return Err(Error::new("revision", "counts from 1"));
    }
    let mut isps: Vec<PowerIsp> = Vec::new();
    for (i, &(isp, power)) in per_isp.iter().enumerate() {
        if usize::try_from(isp).ok() != Some(i + 1) || isp > day {
            return Err(Error::new(
                format!("isps[{i}]"),
                format!("ISP {isp}: a prognosis covers ISPs 1 to {day} in order, without a gap"),
            ));
        }
        let power = watts(power, || format!("isps[{i}].power"))?;
        match isps.last_mut() {
            Some(last) if last.power == power => last.duration += 1,
            _ => isps.push(PowerIsp {
                start: isp,
                duration: 1,
                power,
            }),
        }
    }
    if per_isp.len() != usize::try_from(day).unwrap_or(usize::MAX) {
        return Err(Error::new(
            "isps",
            format!(
                "{} of {day} ISPs: a prognosis covers the whole day",
                per_isp.len()
            ),
        ));
    }
    Ok(FlexPrognosis {
        profile: "flex-prognosis@1".into(),
        market,
        revision,
        isps,
    })
}

/// A `flex-prognosis@1` document, per ISP.
///
/// # Errors
/// Data that is not a `flex-prognosis@1`, or ISPs that do not cover the day from 1 without a
/// gap.
pub fn read_prognosis(data: Value) -> Result<(FlexPrognosis, Vec<(u32, i64)>)> {
    let doc: FlexPrognosis =
        serde_json::from_value(data).map_err(|e| Error::new("data", e.to_string()))?;
    if doc.profile != "flex-prognosis@1" {
        return Err(Error::new(
            "profile",
            format!("{:?} is not flex-prognosis@1", doc.profile),
        ));
    }
    let per_isp: Vec<(u32, i64)> = doc
        .isps
        .iter()
        .flat_map(|i| (i.start..i.start + i.duration).map(move |n| (n, i.power)))
        .collect();
    prognosis_document(doc.market.clone(), doc.revision, &per_isp)?;
    Ok((doc, per_isp))
}
