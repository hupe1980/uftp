//! The text of refusals, pinned: every refusal is a sentence that names what is wrong.
//!
//! One real refusal per `RejectKind` and per §3.5 `RejectionReason`, produced by the
//! library itself, except the two reasons that only the integrator's own state can decide
//! (Barred Sender, Reference Message Revoked). Review a change with `cargo insta review`.
#![cfg(feature = "cs1")]

mod common;

use std::fmt::Write as _;

use common::*;
use uftp::jiff::{SignedDuration, Timestamp};
use uftp::*;

fn opened(m: impl Into<Message>, role: Role) -> Opened {
    let doc = seal(&m.into(), role, &key_for(role)).unwrap().to_xml();
    open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap()
}

fn refused(doc: &str, options: &OpenOptions) -> Rejection {
    open(doc.as_bytes(), options, lookup).unwrap_err()
}

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn offer() -> FlexOffer {
    let option = OfferOption {
        option_reference: "A".into(),
        price: "100".parse().unwrap(),
        min_activation_factor: "0.5".parse().unwrap(),
        isps: vec![PowerIsp {
            span: span(69, 8),
            power: -500_000,
        }],
    };
    flex_request().offer(
        id(3),
        now(),
        at("2026-11-30T16:00:00Z"),
        Currency::EUR,
        vec![option],
    )
}

#[allow(clippy::too_many_lines)] // one row per case, read top to bottom
fn by_kind() -> Vec<(&'static str, Rejection)> {
    let good = seal(&flex_request().into(), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    let conflict = Message::from(flex_request()).encode().unwrap().replacen(
        r#"<ISP Disposition="Available""#,
        r#"<ISP Start="70" MinPower="0" MaxPower="0"/><ISP Disposition="Available""#,
        1,
    );
    let mut guard = ReplayGuard::new()
        .with_max_age(SignedDuration::from_mins(15))
        .with_capacity(1);
    guard
        .check(&opened(flex_order(), Role::Dso), now())
        .unwrap();
    let mut second = flex_order();
    second.header.meta.message_id = id(99);
    vec![
        ("Schema", refused("<FlexRequest/>", &OpenOptions::default())),
        (
            "Limits",
            refused(
                &good,
                &OpenOptions::default().with_limits(Limits::default().with_max_bytes(64)),
            ),
        ),
        (
            "Signature",
            refused(
                &good.replace("Body=\"", "Body=\"AAAA"),
                &OpenOptions::default(),
            ),
        ),
        (
            "KeyLookup",
            refused(
                &good.replace("dso.example", "unknown.example"),
                &OpenOptions::default(),
            ),
        ),
        (
            "LengthRequired",
            transport::check_request(None, None, &Limits::default()).unwrap_err(),
        ),
        (
            "Header",
            transport::check_request(Some("application/json"), Some(10), &Limits::default())
                .unwrap_err(),
        ),
        (
            "RateLimited",
            guard.check(&opened(second, Role::Dso), now()).unwrap_err(),
        ),
        (
            "Rule",
            refused(&seal_raw(&conflict, DSO, "DSO"), &OpenOptions::default()),
        ),
    ]
}

#[allow(clippy::too_many_lines)] // one row per reason
fn by_reason() -> Vec<(RejectionReason, Rejection)> {
    use RejectionReason as R;
    let request = flex_request();
    let o = offer();
    let market = |zone: &str, minutes: u16| Market {
        isp_duration: IspDuration::from_minutes(minutes).unwrap(),
        time_zone: zone.parse().unwrap(),
    };
    let mut wrong_power = flex_request();
    wrong_power.isps[0].min_power = 1_000;
    wrong_power.isps[0].max_power = 0;
    let mut foreign = flex_request();
    foreign.header.meta.sender_domain = "other.example".parse().unwrap();
    let foreign_inner = Message::from(foreign).encode().unwrap();
    let mut guard = ReplayGuard::new().with_max_age(SignedDuration::from_mins(15));
    let first = opened(flex_order(), Role::Dso);
    guard.check(&first, now()).unwrap();
    let mut changed = flex_order();
    changed.order_reference = "ORD-OTHER".into();
    let mut other_point = o.clone();
    other_point.header.congestion_point = "ean.871685900012636544".parse().unwrap();
    let mut wrong_ref = o.clone();
    wrong_ref.flex_request_message_id = Some(id(42));
    let mut other_day = o.clone();
    other_day.header.period = "2026-12-02".parse().unwrap();
    let mut late = o.clone();
    late.expiration = at("2026-11-30T19:00:00Z");
    let mut outside = flex_request();
    outside.isps[0].span = span(200, 1);
    let mut backwards = flex_settlement();
    backwards.period_end = "2026-10-31".parse().unwrap();
    let mut early = o.clone();
    early.expiration = at("2026-11-30T11:00:00Z");
    let later = now().checked_add(SignedDuration::from_mins(30)).unwrap();
    vec![
        (
            R::PowerDiscrepancy,
            Message::from(wrong_power).validate().unwrap_err(),
        ),
        (
            R::InvalidMessage,
            refused(
                &seal_raw(&foreign_inner, DSO, "DSO"),
                &OpenOptions::default(),
            ),
        ),
        (
            R::UnknownRecipient,
            refused(
                &seal(&flex_request().into(), Role::Dso, &dso_key())
                    .unwrap()
                    .to_xml(),
                &OpenOptions::for_recipient("third.example".parse().unwrap()),
            ),
        ),
        (
            R::BarredSender,
            Rejection::because(
                R::BarredSender,
                "dso.example is not authorised in this market.",
            ),
        ),
        (
            R::DuplicateIdentifier,
            guard.check(&opened(changed, Role::Dso), now()).unwrap_err(),
        ),
        (R::AlreadySubmitted, guard.check(&first, now()).unwrap_err()),
        (
            R::IspDurationRejected,
            market("Europe/Amsterdam", 30)
                .check(&request.clone().into())
                .unwrap_err(),
        ),
        (
            R::TimeZoneRejected,
            market("Europe/London", 15)
                .check(&request.clone().into())
                .unwrap_err(),
        ),
        (
            R::InvalidCongestionPoint,
            other_point.check_against(&request, now()).unwrap_err(),
        ),
        (
            R::UnknownReference("FlexRequestMessageID"),
            wrong_ref.check_against(&request, now()).unwrap_err(),
        ),
        (
            R::ReferencePeriodMismatch,
            other_day.check_against(&request, now()).unwrap_err(),
        ),
        (
            R::ReferenceMessageExpired,
            late.check_against(&request, at("2026-11-30T18:00:01Z"))
                .unwrap_err(),
        ),
        (
            R::ReferenceMessageRevoked,
            Rejection::because(
                R::ReferenceMessageRevoked,
                "FlexOffer 03030303-0303-0303-0303-030303030303 was revoked at 13:00.",
            ),
        ),
        (
            R::IspsOutOfBounds,
            Message::from(outside).validate().unwrap_err(),
        ),
        (R::IspConflict, {
            let mut r = flex_request();
            r.isps.push(FlexRequestIsp {
                span: span(70, 1),
                disposition: None,
                min_power: 0,
                max_power: 0,
            });
            Message::from(r).validate().unwrap_err()
        }),
        (
            R::PeriodOutOfBounds,
            Message::from(backwards).validate().unwrap_err(),
        ),
        (
            R::ExpirationOutOfBounds,
            early.check_against(&request, now()).unwrap_err(),
        ),
        (
            R::Other(String::new()),
            guard.check(&first, later).unwrap_err(),
        ),
    ]
    .into_iter()
    .chain(use_case_reasons())
    .collect()
}

/// the reasons of the use cases in §3.6 to §3.10. The library decides eight of them;
/// the rest depend on the integrator's state and are built with `Rejection::because`.
#[allow(clippy::too_many_lines)] // one row per reason
fn use_case_reasons() -> Vec<(RejectionReason, Rejection)> {
    use RejectionReason as R;
    let request = flex_request();
    let o = offer();
    let mut all_available = flex_request();
    for isp in &mut all_available.isps {
        isp.disposition = Some(AvailableRequested::Available);
    }
    let mut both_ways = flex_request();
    both_ways.isps[0].min_power = -10_000;
    both_ways.isps[0].max_power = 10_000;
    let mut gap = d_prognosis();
    gap.isps[0].span = span(1, 99);
    let mut untouched = o.clone();
    untouched.options[0].isps[0].span = span(77, 1);
    let order = || {
        o.order(Some("A"), ActivationFactor::FULL, id(5), now(), "ORD-1")
            .unwrap()
    };
    let mut other_spans = order();
    other_spans.isps[0].span = span(69, 4);
    let mut other_power = order();
    other_power.isps[0].power = -1;
    let mut other_price = order();
    other_price.price = "99".parse().unwrap();
    let mut too_little = order();
    too_little.activation_factor = "0.25".parse().unwrap();
    let state = |r: R, text: &str| (r.clone(), Rejection::because(r, text));
    vec![
        (
            R::InvalidSender,
            too_little.check_against(&o, now()).unwrap_err(),
        ),
        (
            R::LackingRequestedDisposition,
            Message::from(all_available).validate().unwrap_err(),
        ),
        (
            R::RequestedPowerDiscrepancy,
            Message::from(both_ways).validate().unwrap_err(),
        ),
        (R::LackingIsps, Message::from(gap).validate().unwrap_err()),
        (
            R::RequestMismatch,
            untouched.check_against(&request, now()).unwrap_err(),
        ),
        (
            R::IspMismatch,
            other_spans.check_against(&o, now()).unwrap_err(),
        ),
        (
            R::PowerMismatch,
            other_power.check_against(&o, now()).unwrap_err(),
        ),
        (
            R::PriceMismatch,
            other_price.check_against(&o, now()).unwrap_err(),
        ),
        state(
            R::Unauthorized,
            "agr.example is not registered with this CRO.",
        ),
        state(
            R::SubordinateSequence,
            "Revision 2 is lower than revision 3, received earlier.",
        ),
        state(
            R::NoConnections,
            "agr.example has no connections at the Common Reference.",
        ),
        state(
            R::ConnectionConflict,
            "ean.871685900012636543 is at ean.871685900012636544 already.",
        ),
        state(
            R::DeadlineExpired,
            "The reservation could be released until 2026-11-30T10:00:00Z.",
        ),
        state(
            R::PowerValueRejection,
            "ISP 70: 9 GW is not plausible here.",
        ),
        state(
            R::NoBaseline,
            "There is no valid D-Prognosis for 2026-12-01.",
        ),
        state(
            R::NoMutexOfferSupport,
            "This congestion point does not take mutually exclusive options.",
        ),
        state(R::FlexibilityProcured, "The offer was ordered at 13:00."),
        state(R::MissingSettlementItems, "Order ORD-2026-0002 is missing."),
        state(
            R::PeriodStartRejected,
            "The settlement starts after an order in the period.",
        ),
        state(
            R::PeriodEndRejected,
            "The settlement ends before an order in the period.",
        ),
    ]
}

#[test]
fn refusal_texts() {
    let kinds = by_kind();
    let reasons = by_reason();
    let mut table = String::new();
    for (kind, e) in &kinds {
        assert_eq!(format!("{:?}", e.kind()), *kind);
        writeln!(table, "{kind} ({}): {e}", e.http_status()).unwrap();
    }
    table.push('\n');
    for (reason, e) in &reasons {
        let got = e
            .reason()
            .unwrap_or_else(|| panic!("{reason}: no reason in {e}"));
        assert_eq!(
            std::mem::discriminant(got),
            std::mem::discriminant(reason),
            "{reason}: {e}"
        );
        writeln!(table, "{got}: {e}").unwrap();
    }
    // every kind and every reason.
    assert_eq!(kinds.len(), 8);
    assert_eq!(
        reasons.len(),
        38,
        "17 reasons of §3.5, Other, and 20 of the use cases"
    );
    insta::assert_snapshot!(table);
}
