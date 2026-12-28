//! Building each trade message from the one before, and checking it against the one it
//! names (UFTP §4.2.20, §4.2.24).

mod common;

use common::*;
use proptest::prelude::*;
use uftp::jiff::Timestamp;
use uftp::*;

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

fn option(reference: &str, min: &str, power: i64) -> OfferOption {
    OfferOption {
        option_reference: reference.into(),
        price: "100".parse().unwrap(),
        min_activation_factor: min.parse().unwrap(),
        isps: vec![PowerIsp {
            span: span(69, 8),
            power,
        }],
    }
}

fn offer() -> FlexOffer {
    flex_request().offer(
        id(3),
        at("2026-11-30T12:05:00Z"),
        at("2026-11-30T16:00:00Z"),
        Currency::EUR,
        vec![option("A", "1.00", -500_000), option("B", "0.5", -250_000)],
    )
}

fn order_b(factor: &str) -> Result<FlexOrder, Rejection> {
    offer().order(
        Some("B"),
        factor.parse().unwrap(),
        id(5),
        at("2026-11-30T13:00:00Z"),
        "ORD-1",
    )
}

#[test]
fn an_offer_built_from_a_request_copies_what_it_must() {
    let req = flex_request();
    let o = offer();
    assert_eq!(o.header.period, req.header.period);
    assert_eq!(o.header.congestion_point, req.header.congestion_point);
    assert_eq!(o.header.isp_duration, req.header.isp_duration);
    assert_eq!(o.header.time_zone, req.header.time_zone);
    assert_eq!(
        o.header.meta.conversation_id,
        req.header.meta.conversation_id
    );
    assert_eq!(
        o.header.meta.sender_domain,
        req.header.meta.recipient_domain
    );
    assert_eq!(o.flex_request_message_id, Some(req.header.meta.message_id));
    assert_eq!(o.unsolicited, Some(false));
    o.check_against(&req, now()).unwrap();
    xsd_valid(&Message::from(o).encode().unwrap());
}

#[test]
fn an_order_copies_the_option_unchanged() {
    let o = offer();
    let order = order_b("0.5").unwrap();
    assert_eq!(order.isps, o.options[1].isps);
    assert_eq!(order.option_reference.as_deref(), Some("B"));
    assert_eq!(order.flex_offer_message_id, Some(o.header.meta.message_id));
    assert_eq!(order.price, o.options[1].price);
    assert_eq!(order.header.meta.sender_domain.as_str(), DSO);
    order.check_against(&o, now()).unwrap();
    xsd_valid(&Message::from(order).encode().unwrap());
}

#[test]
fn an_activation_factor_below_the_minimum_is_refused() {
    let e = order_b("0.4").unwrap_err();
    assert!(e.message().contains("MinActivationFactor"), "{e}");
    let mut order = order_b("0.5").unwrap();
    order.activation_factor = "0.4".parse().unwrap();
    assert!(order.check_against(&offer(), now()).is_err());
}

#[test]
fn every_mismatch_has_its_reason() {
    use RejectionReason as R;
    let o = offer();
    let reason = |f: &dyn Fn(&mut FlexOrder)| {
        let mut order = order_b("0.5").unwrap();
        f(&mut order);
        order
            .check_against(&o, now())
            .unwrap_err()
            .reason()
            .cloned()
            .unwrap()
    };
    assert_eq!(
        reason(&|x| x.isps[0].power = -1),
        R::PowerMismatch,
        "ISP list copied unchanged"
    );
    assert_eq!(
        reason(&|x| x.header.period = "2026-12-02".parse().unwrap()),
        R::ReferencePeriodMismatch
    );
    assert_eq!(
        reason(&|x| x.header.congestion_point = ea("ean.871685900000000009")),
        R::InvalidCongestionPoint
    );
    assert_eq!(
        reason(&|x| x.flex_offer_message_id = Some(id(99))),
        R::UnknownReference("FlexOfferMessageID")
    );
    assert_eq!(
        reason(&|x| x.option_reference = Some("C".into())),
        R::UnknownReference("OptionReference")
    );
    assert_eq!(
        reason(&|x| x.header.meta.sender_domain = "other.example".parse().unwrap()),
        R::UnknownReference("FlexOfferMessageID"),
        "another DSO cannot order this offer"
    );
    assert_eq!(
        reason(&|x| x.currency = "USD".parse().unwrap()),
        R::PriceMismatch
    );
    assert_eq!(
        reason(&|x| x.header.time_zone = "Europe/Berlin".parse().unwrap()),
        R::TimeZoneRejected
    );
}

#[test]
fn an_offer_with_several_options_needs_a_named_one() {
    let e = offer()
        .order(None, ActivationFactor::FULL, id(5), now(), "ORD-1")
        .unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("OptionReference"))
    );
    let mut single = offer();
    single.options.truncate(1);
    assert!(
        single
            .order(None, ActivationFactor::FULL, id(5), now(), "ORD-1")
            .is_ok()
    );
}

#[test]
fn offers_are_checked_against_their_request() {
    use RejectionReason as R;
    let req = flex_request();
    // Received after the request expired: the offer's own TimeStamp (12:00) does not save it.
    let mut late = offer();
    late.expiration = at("2026-11-30T19:00:00Z");
    late.check_against(&req, now()).unwrap();
    assert_eq!(
        late.check_against(&req, at("2026-11-30T18:00:01Z"))
            .unwrap_err()
            .reason(),
        Some(&R::ReferenceMessageExpired)
    );
    let mut backwards = offer();
    backwards.expiration = at("2026-11-30T12:00:00Z");
    assert_eq!(
        backwards.check_against(&req, now()).unwrap_err().reason(),
        Some(&R::ExpirationOutOfBounds)
    );
    let mut wrong = offer();
    wrong.flex_request_message_id = Some(id(42));
    assert_eq!(
        wrong.check_against(&req, now()).unwrap_err().reason(),
        Some(&R::UnknownReference("FlexRequestMessageID"))
    );
}

#[test]
fn revocations_are_checked_against_their_offer() {
    let o = offer();
    let rv = FlexOfferRevocation {
        meta: Metadata::new(
            AGR.parse().unwrap(),
            DSO.parse().unwrap(),
            at("2026-11-30T13:00:00Z"),
            id(13),
        )
        .in_conversation(id(1)),
        flex_offer_message_id: o.header.meta.message_id,
    };
    rv.check_against(&o, now()).unwrap();
    assert_eq!(
        rv.check_against(&o, at("2026-11-30T17:00:00Z"))
            .unwrap_err()
            .reason(),
        Some(&RejectionReason::ReferenceMessageExpired)
    );
    let mut foreign = rv;
    foreign.meta.sender_domain = "other.example".parse().unwrap();
    assert!(foreign.check_against(&o, now()).is_err());
}

#[test]
fn market_checks_isp_duration_and_utc_offset() {
    let market = Market {
        isp_duration: IspDuration::PT15M,
        time_zone: "Europe/Amsterdam".parse().unwrap(),
    };
    market.check(&flex_request().into()).unwrap();

    let mut berlin = flex_request();
    berlin.header.time_zone = "Europe/Berlin".parse().unwrap();
    market.check(&berlin.into()).unwrap();

    let mut london = flex_request();
    london.header.time_zone = "Europe/London".parse().unwrap();
    assert_eq!(
        market.check(&london.into()).unwrap_err().reason(),
        Some(&RejectionReason::TimeZoneRejected)
    );

    let mut half_hour = flex_request();
    half_hour.header.isp_duration = IspDuration::from_minutes(30).unwrap();
    assert_eq!(
        market.check(&half_hour.into()).unwrap_err().reason(),
        Some(&RejectionReason::IspDurationRejected)
    );

    // Messages without a zone pass.
    market.check(&test_message().into()).unwrap();
    // Portfolio messages are checked by their TimeZone too.
    let mut q = agr_portfolio_query();
    q.time_zone = "Europe/Lisbon".parse().unwrap();
    assert!(market.check(&q.into()).is_err());
}

// a reference is valid up to and including its expiration.
#[test]
fn expiration_instants_are_inclusive() {
    let req = flex_request();
    let mut on_time = offer();
    on_time.expiration = at("2026-11-30T19:00:00Z");
    on_time.check_against(&req, req.expiration).unwrap();

    let o = offer();
    let order = order_b("1").unwrap();
    order.check_against(&o, o.expiration).unwrap();
    // §3.5 Reference message expired: a second later it is too late, although the order's
    // own TimeStamp lies before the expiry.
    let late = o
        .expiration
        .checked_add(uftp::jiff::SignedDuration::from_secs(1))
        .unwrap();
    assert!(order.header.meta.timestamp < o.expiration);
    assert_eq!(
        order.check_against(&o, late).unwrap_err().reason(),
        Some(&RejectionReason::ReferenceMessageExpired)
    );

    let rv = FlexOfferRevocation {
        meta: Metadata::new(
            AGR.parse().unwrap(),
            DSO.parse().unwrap(),
            o.expiration,
            id(13),
        )
        .in_conversation(id(1)),
        flex_offer_message_id: o.header.meta.message_id,
    };
    rv.check_against(&o, o.expiration).unwrap();
}

#[test]
fn an_option_reference_must_name_one_option() {
    let mut o = offer();
    o.options = vec![o.options[0].clone(), o.options[0].clone()];
    let name = o.options[0].option_reference.clone();
    let e = o.option(Some(&name)).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("OptionReference"))
    );
    assert!(e.message().contains("ambiguous"), "{e}");
    o.options[1].option_reference = "other".into();
    o.option(Some(&name)).unwrap();
}

// Market::check reads the zone and ISP length of every type that
// has them, not only FlexRequest's.
#[test]
fn market_checks_every_type_that_carries_a_zone() {
    let london = Market {
        isp_duration: IspDuration::PT15M,
        time_zone: "Europe/London".parse().unwrap(),
    };
    let half_hour = Market {
        isp_duration: IspDuration::from_minutes(30).unwrap(),
        time_zone: "Europe/Amsterdam".parse().unwrap(),
    };
    let zoned = [
        "FlexRequest",
        "FlexOffer",
        "FlexOrder",
        "D-Prognosis",
        "FlexReservationUpdate",
        "Metering",
        "AGRPortfolioUpdate",
        "AGRPortfolioQuery",
        "AGRPortfolioQueryResponse",
        "DSOPortfolioUpdate",
        "DSOPortfolioQuery",
        "DSOPortfolioQueryResponse",
    ];
    let with_isps = &zoned[..6];
    let mut seen = 0;
    for (m, _) in all_messages() {
        let name = m.type_name();
        let zone = london.check(&m).err().and_then(|e| e.reason().cloned());
        let isp = half_hour.check(&m).err().and_then(|e| e.reason().cloned());
        if zoned.contains(&name) {
            seen += 1;
            assert_eq!(zone, Some(RejectionReason::TimeZoneRejected), "{name}");
        } else {
            assert_eq!(zone, None, "{name}");
        }
        // A settlement has no ISP-Duration of its own (SS-20): its ISPs 69–76 are read in
        // the 30-minute market's 48-ISP day and are out of bounds there.
        let expected = if name == "FlexSettlement" {
            Some(RejectionReason::IspsOutOfBounds)
        } else {
            with_isps
                .contains(&name)
                .then_some(RejectionReason::IspDurationRejected)
        };
        assert_eq!(isp, expected, "{name}");
    }
    assert_eq!(seen, zoned.len());
}

#[test]
fn an_unsolicited_offer_needs_no_request() {
    let o = FlexOffer::unsolicited(
        header(AGR, DSO, 3, "2026-12-01"),
        at("2026-11-30T16:00:00Z"),
        Currency::EUR,
        vec![OfferOption::new(
            "A",
            "100".parse().unwrap(),
            vec![PowerIsp {
                span: span(69, 8),
                power: -500_000,
            }],
        )],
    );
    assert_eq!(o.unsolicited, Some(true));
    assert_eq!(o.flex_request_message_id, None);
    assert_eq!(
        (o.contract_id.as_ref(), o.baseline_reference.as_ref()),
        (None, None)
    );
    assert_eq!(o.d_prognosis_message_id, None);
    let m = Message::from(o.clone());
    m.validate().unwrap();
    assert!(xsd_valid(&m.encode().unwrap()));
    // It names no request, so it answers none.
    assert!(o.check_against(&flex_request(), now()).is_err());
}

#[test]
fn a_direct_order_needs_no_offer() {
    let isps = vec![PowerIsp {
        span: span(69, 8),
        power: -300_000,
    }];
    let o = FlexOrder::unsolicited(
        header(DSO, AGR, 5, "2026-12-01"),
        isps.clone(),
        "95.00".parse().unwrap(),
        Currency::EUR,
        "ORD-7",
    );
    assert_eq!(o.unsolicited, Some(true));
    assert_eq!(
        (o.flex_offer_message_id, o.option_reference.as_ref()),
        (None, None)
    );
    assert_eq!(o.activation_factor, ActivationFactor::FULL);
    assert_eq!(o.isps, isps);
    assert_eq!(o.order_reference, "ORD-7");
    let m = Message::from(o.clone());
    m.validate().unwrap();
    assert!(xsd_valid(&m.encode().unwrap()));
    assert!(o.check_against(&offer(), now()).is_err());
    // Under a bilateral contract, the ContractID is the DSO's to set; settling copies it.
    let mut o = o;
    o.contract_id = Some("C-1".into());
    assert_eq!(o.settlement(vec![]).contract_id.as_deref(), Some("C-1"));
}

#[test]
fn a_revocation_built_from_its_offer_passes_its_check() {
    let offer = offer();
    let r = offer.revoke(id(9), at("2026-11-30T13:00:00Z"));
    assert_eq!(r.flex_offer_message_id, offer.header.meta.message_id);
    assert_eq!(r.meta.sender_domain, offer.header.meta.sender_domain);
    assert_eq!(r.meta.recipient_domain, offer.header.meta.recipient_domain);
    assert_eq!(r.meta.conversation_id, offer.header.meta.conversation_id);
    assert_eq!(
        (r.meta.message_id, r.meta.timestamp),
        (id(9), at("2026-11-30T13:00:00Z"))
    );
    r.check_against(&offer, now()).unwrap();
    assert!(xsd_valid(&Message::from(r).encode().unwrap()));
    // Received after the offer expired, the check refuses it.
    let late = offer.revoke(id(10), at("2026-11-30T15:59:59Z"));
    assert!(
        late.check_against(&offer, at("2026-11-30T16:00:01Z"))
            .is_err()
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn the_unsolicited_constructors_always_build_valid_messages(
        start in 1u32..=96,
        len in 1u32..=8,
        power in any::<i64>(),
        cents in -100_000_000i64..100_000_000,
        minutes in 0i64..240,
    ) {
        let duration = len.min(97 - start);
        let isps = vec![PowerIsp { span: span(start, duration), power }];
        let price = Amount::new(rust_decimal::Decimal::new(cents, 2)).unwrap();
        let offer = FlexOffer::unsolicited(
            header(AGR, DSO, 3, "2026-12-01"),
            at("2026-11-30T16:00:00Z"),
            Currency::EUR,
            vec![OfferOption::new("A", price, isps.clone())],
        );
        let order = FlexOrder::unsolicited(
            header(DSO, AGR, 5, "2026-12-01"), isps, price, Currency::EUR, "ORD-1",
        );
        let revocation = offer.revoke(id(9), at("2026-11-30T12:00:00Z") + uftp::jiff::SignedDuration::from_mins(minutes));
        prop_assert!(revocation.check_against(&offer, now()).is_ok());
        for m in [Message::from(offer), order.into(), revocation.into()] {
            let xml = m.encode().unwrap();
            prop_assert!(xsd_valid(&xml), "{}", xml);
        }
    }
}
