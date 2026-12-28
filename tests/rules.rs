//! The use-case rules of UFTP 3.1.0 §3.6–§3.10 and the time rules of §3.5.

mod common;

use common::*;
use uftp::jiff::{SignedDuration, Timestamp};
use uftp::*;

use RejectionReason as R;

fn reason(r: Result<(), Rejection>) -> (Option<RejectionReason>, Option<String>) {
    let e = r.expect_err("a refusal");
    (e.reason().cloned(), e.location().map(str::to_owned))
}

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

// --- FlexRequest (§3.8.2) -------------------------------------------

#[test]
fn a_request_without_a_requested_isp_is_lacking_requested_disposition() {
    let mut r = flex_request();
    for isp in &mut r.isps {
        isp.disposition = Some(AvailableRequested::Available);
    }
    assert_eq!(
        reason(Message::from(r.clone()).validate()),
        (
            Some(R::LackingRequestedDisposition),
            Some("FlexRequest".into())
        )
    );
    // An ISP without Disposition is not Requested either (the XSD has no default).
    for isp in &mut r.isps {
        isp.disposition = None;
    }
    assert_eq!(
        reason(Message::from(r).validate()).0,
        Some(R::LackingRequestedDisposition)
    );
}

#[test]
fn a_requested_isp_needs_a_direction() {
    let mut r = flex_request();
    r.isps[0].min_power = -10_000;
    r.isps[0].max_power = 10_000;
    assert_eq!(
        reason(Message::from(r.clone()).validate()),
        (
            Some(R::RequestedPowerDiscrepancy),
            Some("FlexRequest/ISP[1]".into())
        )
    );
    // MinPower 0 with MaxPower above it asks for more: a direction (boundary of the rule).
    let mut up = flex_request();
    up.isps[0].min_power = 0;
    up.isps[0].max_power = 10_000;
    Message::from(up).validate().unwrap();
    // Available ISPs may span both directions.
    r.isps[0].disposition = Some(AvailableRequested::Available);
    r.isps.push(FlexRequestIsp::requested(
        IspSpan::new(80, 1).unwrap(),
        -1,
        0,
    ));
    Message::from(r).validate().unwrap();
}

#[test]
fn min_above_max_is_a_power_discrepancy() {
    let mut r = flex_request();
    r.isps[1].min_power = 1;
    r.isps[1].max_power = 0;
    assert_eq!(
        reason(Message::from(r).validate()),
        (Some(R::PowerDiscrepancy), Some("FlexRequest/ISP[2]".into()))
    );
}

#[test]
fn an_expiration_after_the_last_isp_is_out_of_bounds() {
    // ISPs 69–77 of 2026-12-01 in Amsterdam end at 19:15 local, 18:15Z.
    let mut r = flex_request();
    r.expiration = at("2026-12-01T18:15:01Z");
    assert_eq!(
        reason(Message::from(r.clone()).validate()),
        (
            Some(R::ExpirationOutOfBounds),
            Some("FlexRequest/@ExpirationDateTime".into())
        )
    );
    r.expiration = at("2026-12-01T18:15:00Z");
    Message::from(r).validate().unwrap();
}

#[test]
fn an_offer_expiring_after_its_last_isp_is_out_of_bounds() {
    let mut o = flex_offer();
    let last_end = at("2026-12-01T18:00:00Z"); // ISPs 69–76 end at 19:00 local
    o.expiration = last_end.checked_add(SignedDuration::from_secs(1)).unwrap();
    assert_eq!(
        reason(Message::from(o.clone()).validate()).0,
        Some(R::ExpirationOutOfBounds)
    );
    o.expiration = last_end;
    Message::from(o).validate().unwrap();
}

// --- D-Prognosis (§3.8 "Lacking ISPs") ---------------------------------------------------

#[test]
fn a_prognosis_must_cover_every_isp_of_its_day() {
    let mut p = d_prognosis(); // 2026-10-25: 100 ISPs
    p.isps = vec![
        PowerIsp {
            span: IspSpan::new(1, 49).unwrap(),
            power: 1,
        },
        PowerIsp {
            span: IspSpan::new(51, 50).unwrap(),
            power: 1,
        },
    ];
    let e = Message::from(p).validate().unwrap_err();
    assert_eq!(e.reason(), Some(&R::LackingIsps));
    assert!(e.to_string().contains("ISP 50"), "{e}");
}

// --- FlexOffer against its request (§3.8 "Request mismatch") ---------------------------

fn option(span: IspSpan, power: i64, price: &str) -> OfferOption {
    OfferOption {
        option_reference: "A".into(),
        price: price.parse().unwrap(),
        min_activation_factor: "1".parse().unwrap(),
        isps: vec![PowerIsp { span, power }],
    }
}

#[test]
fn an_offer_must_touch_a_requested_isp() {
    let req = flex_request(); // Requested: 69–76; Available: 77
    let make = |span: IspSpan| {
        req.offer(
            id(3),
            now(),
            at("2026-11-30T16:00:00Z"),
            Currency::EUR,
            vec![option(span, -1, "1")],
        )
    };
    assert_eq!(
        reason(make(IspSpan::new(77, 1).unwrap()).check_against(&req, now())).0,
        Some(R::RequestMismatch)
    );
    make(IspSpan::new(76, 2).unwrap())
        .check_against(&req, now())
        .unwrap();
}

// --- FlexOrder against its offer (§3.8 "ISP/Power/Price mismatch") -----------------------

#[test]
fn an_order_must_copy_its_option() {
    let req = flex_request();
    let o = req.offer(
        id(3),
        now(),
        at("2026-11-30T16:00:00Z"),
        Currency::EUR,
        vec![option(IspSpan::new(69, 8).unwrap(), -500_000, "180.00")],
    );
    let order = || {
        o.order(Some("A"), ActivationFactor::FULL, id(5), now(), "ORD-1")
            .unwrap()
    };
    order().check_against(&o, now()).unwrap();

    let mut spans = order();
    spans.isps[0].span = IspSpan::new(69, 4).unwrap();
    assert_eq!(
        reason(spans.check_against(&o, now())).0,
        Some(R::IspMismatch)
    );

    let mut power = order();
    power.isps[0].power = -400_000;
    assert_eq!(
        reason(power.check_against(&o, now())).0,
        Some(R::PowerMismatch)
    );

    let mut price = order();
    price.price = "170".parse().unwrap();
    assert_eq!(
        reason(price.check_against(&o, now())),
        (Some(R::PriceMismatch), Some("FlexOrder/@Price".into()))
    );
    // The same amount at another scale is the same price.
    let mut scale = order();
    scale.price = "180".parse().unwrap();
    scale.check_against(&o, now()).unwrap();
}

// --- Portfolios -----------------------------------------------------------------

#[test]
fn check_periods_wants_portfolio_periods_ordered_and_nested() {
    let mut a = agr_portfolio_update();
    a.connections[0].end_period = Some(date("2020-01-01"));
    let e = a.check_periods().unwrap_err();
    assert_eq!(e.reason(), Some(&R::PeriodOutOfBounds), "{e}");
    // The CRO decides (§3.6.1): the message itself is valid.
    Message::from(a).validate().unwrap();

    let mut d = dso_portfolio_update();
    d.congestion_points[0].end_period = Some(date("2020-01-01"));
    assert_eq!(
        d.check_periods().unwrap_err().reason(),
        Some(&R::PeriodOutOfBounds)
    );

    let mut outside = dso_portfolio_update();
    let cp = &mut outside.congestion_points[0];
    cp.end_period = Some(date("2027-12-31"));
    cp.connections[0].end_period = Some(date("2028-06-30"));
    let e = outside.check_periods().unwrap_err();
    assert_eq!(e.reason(), Some(&R::PeriodOutOfBounds));
    assert!(e.location().unwrap().ends_with("Connection[1]"), "{e:?}");

    let mut early = dso_portfolio_update();
    early.congestion_points[0].connections[0].start_period = date("2026-11-30");
    assert_eq!(
        early.check_periods().unwrap_err().reason(),
        Some(&R::PeriodOutOfBounds)
    );

    dso_portfolio_update().check_periods().unwrap();
    agr_portfolio_update().check_periods().unwrap();
}

#[test]
fn a_congestion_point_is_removed_by_ending_it_today() {
    // §3.6.1: EndPeriod is the current time; the connections expire with the point.
    let mut m = dso_portfolio_update();
    m.congestion_points[0].start_period = date("2026-01-01");
    m.congestion_points[0].end_period = Some(date("2026-11-30"));
    assert_eq!(m.congestion_points[0].connections[0].end_period, None);
    let m = Message::from(m);
    let xml = m.encode().unwrap();
    assert!(xsd_valid(&xml));
    assert_eq!(
        Message::decode_unverified(&xml, DecodeOptions::default()).unwrap(),
        m
    );
}

// --- check_time (§3.5) ------------------------------------------------------------------

#[test]
fn a_flex_message_for_a_day_that_is_over_is_out_of_bounds() {
    // 2026-12-01 in Amsterdam ends at 2026-12-01T23:00:00Z. A FlexOrder has no
    // ExpirationDateTime, so only the Period rule applies.
    let m = Message::from(flex_order());
    m.check_time(at("2026-11-30T12:00:00Z")).unwrap();
    m.check_time(at("2026-12-01T22:59:59Z")).unwrap();
    let e = m.check_time(at("2026-12-01T23:00:00Z")).unwrap_err();
    assert_eq!(e.reason(), Some(&R::PeriodOutOfBounds));
    assert_eq!(e.location(), Some("FlexOrder/@Period"));
}

#[test]
fn an_expired_request_or_offer_is_out_of_bounds() {
    // the offer expires at 16:00Z.
    let o = Message::from(flex_offer());
    let expiry = match &o {
        Message::FlexOffer(x) => x.expiration,
        _ => unreachable!(),
    };
    o.check_time(expiry).unwrap();
    let e = o
        .check_time(expiry.checked_add(SignedDuration::from_secs(1)).unwrap())
        .unwrap_err();
    assert_eq!(e.reason(), Some(&R::ExpirationOutOfBounds));
    assert_eq!(e.location(), Some("FlexOffer/@ExpirationDateTime"));
}

#[test]
fn messages_without_a_flex_period_pass_check_time() {
    let years_later = at("2030-01-01T00:00:00Z");
    for (m, _) in all_messages() {
        let flex = matches!(
            m.type_name(),
            "FlexRequest" | "FlexOffer" | "FlexOrder" | "D-Prognosis" | "FlexReservationUpdate"
        );
        assert_eq!(
            m.check_time(years_later).is_err(),
            flex,
            "{}",
            m.type_name()
        );
    }
}
