//! Every message type round-trips through seal and open, and every encoding is valid by
//! the pinned UFTP 3.1.0 XSDs, as judged by xmllint (an independent voter).
#![cfg(feature = "cs1")]

mod common;

use common::*;
use proptest::prelude::*;
use uftp::*;

#[test]
fn all_26_types_round_trip_and_validate() {
    let all = all_messages();
    let names: std::collections::BTreeSet<_> = all.iter().map(|(m, _)| m.type_name()).collect();
    assert_eq!(names.len(), 26, "{names:?}");
    assert_eq!(Message::TYPE_NAMES.len(), 26);
    for (message, role) in all {
        let xml = message.encode().unwrap();
        xsd_valid(&xml);
        let signed = seal(&message, role, &key_for(role)).unwrap();
        let doc = signed.to_xml();
        xsd_valid(&doc);
        let opened = open(doc.as_bytes(), &OpenOptions::default(), lookup)
            .unwrap_or_else(|e| panic!("{}: {e}", message.type_name()));
        assert_eq!(opened.message(), &message, "{}", message.type_name());
    }
}

#[test]
fn replies_copy_the_conversation() {
    let req = flex_request();
    let resp = req.reply(Reply::accepted(id(2), now()));
    assert_eq!(
        resp.header().meta().conversation_id,
        req.header.meta.conversation_id
    );
    assert_eq!(
        resp.header().meta().sender_domain,
        req.header.meta.recipient_domain
    );
    assert_eq!(
        resp.header().meta().recipient_domain,
        req.header.meta.sender_domain
    );
    assert_eq!(resp.flex_request_message_id(), req.header.meta.message_id);
}

#[test]
fn settlement_without_contracts_is_refused_unless_relaxed() {
    let mut s = flex_settlement();
    s.contract_settlements.clear();
    let e = Message::from(s.clone()).encode().unwrap_err();
    assert!(e.rule_ref().contains("SS-02"), "{e}");
}

#[test]
fn rejections_name_the_location() {
    let mut r = flex_request();
    r.isps.push(FlexRequestIsp {
        span: span(70, 1),
        disposition: None,
        min_power: 0,
        max_power: 0,
    });
    let e = Message::from(r).encode().unwrap_err();
    assert_eq!(e.location(), Some("FlexRequest/ISP[3]"));
    assert!(e.message().contains("ISP 70 is addressed twice"), "{e}");
}

#[test]
fn extension_elements_in_a_namespace_are_ignored() {
    // UFTP §4.2: extra elements are allowed when they have an explicit, non-default namespace.
    let xml = Message::from(flex_request()).encode().unwrap();
    let extended = xml.replacen(
        "><ISP ",
        r#" xmlns:x="urn:example:ext"><x:Note text="hi"/><ISP "#,
        1,
    );
    assert_ne!(xml, extended);
    let doc = sign_and_wrap(&extended);
    let opened = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap();
    assert_eq!(opened.message(), &Message::FlexRequest(flex_request()));
    let foreign = xml.replacen("><ISP ", r#"><Note text="hi"/><ISP "#, 1);
    let e = open(
        sign_and_wrap(&foreign).as_bytes(),
        &OpenOptions::default(),
        lookup,
    )
    .unwrap_err();
    assert!(e.message().contains("<Note> is not allowed"), "{e}");
}

fn sign_and_wrap(inner: &str) -> String {
    use base64::Engine as _;
    use ed25519_dalek::Signer as _;
    let k = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let mut body = k.sign(inner.as_bytes()).to_bytes().to_vec();
    body.extend_from_slice(inner.as_bytes());
    format!(
        r#"<SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body="{}"/>"#,
        base64::engine::general_purpose::STANDARD.encode(body)
    )
}

// --- generated instances ------------------------------------------------------------------

fn text() -> impl Strategy<Value = String> {
    // Printable text with the characters XML must escape, plus tab and newline.
    proptest::collection::vec(
        prop_oneof![
            Just('&'),
            Just('<'),
            Just('>'),
            Just('"'),
            Just('\''),
            Just('\t'),
            Just('\n'),
            Just('é'),
            proptest::char::range('a', 'z')
        ],
        1..20,
    )
    .prop_map(|v| v.into_iter().collect())
}

fn amount() -> impl Strategy<Value = Amount> {
    (-10_000_000_i64..10_000_000, 0u32..=4)
        .prop_map(|(m, s)| Amount::new(rust_decimal::Decimal::new(m, s)).unwrap())
}

/// Non-overlapping spans inside a day of `count` ISPs.
fn spans(count: u32) -> impl Strategy<Value = Vec<IspSpan>> {
    proptest::collection::btree_set(1..=count, 1..12).prop_flat_map(move |starts| {
        let starts: Vec<u32> = starts.into_iter().collect();
        let n = starts.len();
        proptest::collection::vec(1u32..6, n).prop_map(move |durs| {
            let mut out = Vec::new();
            let mut floor = 1;
            for (s, d) in starts.iter().zip(durs) {
                let s = (*s).max(floor);
                if s > count {
                    break;
                }
                let d = d.min(count - s + 1);
                out.push(IspSpan::new(s, d).unwrap());
                floor = s + d;
            }
            out
        })
    })
}

fn day() -> impl Strategy<Value = (&'static str, u32)> {
    prop_oneof![
        Just(("2026-12-01", 96)),
        Just(("2026-03-29", 92)),
        Just(("2026-10-25", 100))
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn flex_request_round_trips((period, count) in day(), sp in spans(100), rev in any::<i64>(), cid in proptest::option::of(text()), lo in -1_000_000_000i64..0, hi in 0i64..1_000_000_000) {
        let sp: Vec<_> = sp.into_iter().filter(|s| s.end() <= count).collect();
        prop_assume!(!sp.is_empty());
        let mut r = flex_request();
        r.header = header(DSO, AGR, 1, period);
        r.revision = rev;
        r.contract_id = cid;
        // one Requested ISP with a direction; the others Available, in both directions.
        r.isps = sp.into_iter().enumerate().map(|(i, span)| if i == 0 {
            FlexRequestIsp::requested(span, lo, 0)
        } else {
            FlexRequestIsp::available(span, lo, hi)
        }).collect();
        r.expiration = "2026-01-01T00:00:00Z".parse().unwrap(); // before every generated day ends
        let m = Message::from(r);
        let doc = seal(&m, Role::Dso, &dso_key()).unwrap().to_xml();
        prop_assert_eq!(open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap().into_message(), m);
    }

    #[test]
    fn flex_offer_round_trips(sp in spans(96), price in amount(), reference in text(), factor in 1u32..=100) {
        let mut o = flex_offer();
        o.options[0].isps = sp.into_iter().map(|span| PowerIsp { span, power: -1000 }).collect();
        o.options[0].price = price;
        o.options[0].option_reference = reference;
        o.options[0].min_activation_factor = ActivationFactor::new(rust_decimal::Decimal::new(i64::from(factor), 2)).unwrap();
        let m = Message::from(o);
        let doc = seal(&m, Role::Agr, &agr_key()).unwrap().to_xml();
        prop_assert_eq!(open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap().into_message(), m);
    }

    #[test]
    fn flex_settlement_round_trips(sp in spans(96), price in amount(), penalty in amount(), reason in proptest::option::of(text()), powers in proptest::array::uniform5(-1_000_000i64..1_000_000)) {
        let mut s = flex_settlement();
        s.rejection_reason = reason;
        s.order_settlements[0].price = price;
        s.order_settlements[0].penalty = penalty;
        s.order_settlements[0].isps = sp.into_iter().map(|span| SettlementIsp { span, baseline_power: powers[0], ordered_flex_power: powers[1], actual_power: powers[2], delivered_flex_power: powers[3], power_deficiency: powers[4] }).collect();
        let m = Message::from(s);
        let doc = seal(&m, Role::Dso, &dso_key()).unwrap().to_xml();
        prop_assert_eq!(open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap().into_message(), m);
    }
}

#[test]
fn generated_encodings_validate_against_the_xsd() {
    // A sample of generated instances through xmllint (slower than the round trips above).
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig {
        cases: 24,
        ..ProptestConfig::default()
    });
    runner
        .run(
            &(day(), spans(100), text(), amount()),
            |((period, count), sp, t, a)| {
                let sp: Vec<_> = sp.into_iter().filter(|s| s.end() <= count).collect();
                if sp.is_empty() {
                    return Ok(());
                }
                let mut o = flex_order();
                o.header = header(DSO, AGR, 5, period);
                o.isps = sp
                    .into_iter()
                    .map(|span| PowerIsp { span, power: 7 })
                    .collect();
                o.order_reference = t;
                o.price = a;
                xsd_valid(&Message::from(o).encode().unwrap());
                Ok(())
            },
        )
        .unwrap();
}

// --- the 10 types of AGR–CRO, CRO–DSO and metering ---------------------------------------

fn address() -> impl Strategy<Value = EntityAddress> {
    prop_oneof![
        "[0-9]{12,34}".prop_map(|d| format!("ean.{d}")),
        "[a-z]{1,8}:[a-z0-9]{1,8}".prop_map(|n| format!("ea1.2026-11.{n}")),
    ]
    .prop_map(|s| s.parse().unwrap())
}

fn period() -> impl Strategy<Value = uftp::jiff::civil::Date> {
    (2020i16..2040, 1i8..=12, 1i8..=28).prop_map(|(y, m, d)| uftp::jiff::civil::date(y, m, d))
}

fn connection() -> impl Strategy<Value = PortfolioConnection> {
    (address(), period(), proptest::option::of(period())).prop_map(|(e, s, end)| {
        PortfolioConnection {
            entity_address: e,
            start_period: s,
            // a range does not end before it starts.
            end_period: end.map(|e| e.max(s)),
        }
    })
}

fn redispatch() -> impl Strategy<Value = RedispatchBy> {
    prop_oneof![Just(RedispatchBy::Agr), Just(RedispatchBy::Dso)]
}

fn views() -> impl Strategy<Value = Vec<DsoView>> {
    let point = (
        address(),
        any::<bool>(),
        redispatch(),
        proptest::option::of(redispatch()),
        proptest::collection::vec(address(), 1..4),
    )
        .prop_map(|(e, m, d, i, c)| PortfolioCongestionPoint {
            entity_address: e,
            mutex_offers_supported: m,
            day_ahead_redispatch_by: d,
            intraday_redispatch_by: i,
            connections: c,
        });
    let portfolio =
        ("[a-z]{2,6}", proptest::collection::vec(point, 1..3)).prop_map(|(d, c)| DsoPortfolio {
            dso_domain: format!("{d}.example").parse().unwrap(),
            congestion_points: c,
        });
    let view = (
        proptest::collection::vec(portfolio, 1..3),
        proptest::collection::vec(address(), 0..3),
    )
        .prop_map(|(p, c)| DsoView {
            portfolios: p,
            connections: c,
        });
    proptest::collection::vec(view, 1..3)
}

fn round_trip(m: &Message, role: Role) -> Result<(), TestCaseError> {
    let doc = seal(m, role, &key_for(role)).unwrap().to_xml();
    prop_assert_eq!(
        &open(doc.as_bytes(), &OpenOptions::default(), lookup)
            .unwrap()
            .into_message(),
        m
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn agr_portfolio_update_round_trips(c in proptest::collection::vec(connection(), 1..8)) {
        let mut u = agr_portfolio_update();
        u.connections = c;
        round_trip(&u.into(), Role::Agr)?;
    }

    #[test]
    fn agr_portfolio_query_response_round_trips(v in views(), p in period()) {
        let mut q = agr_portfolio_query();
        q.period = p;
        round_trip(&q.reply(Reply::accepted(id(2), now()), v).into(), Role::Cro)?;
    }

    #[test]
    fn dso_portfolio_update_round_trips(points in proptest::collection::vec((address(), period(), proptest::option::of(period()), any::<bool>(), redispatch(), proptest::option::of(redispatch()), proptest::collection::vec(connection(), 1..4)), 1..4)) {
        let mut u = dso_portfolio_update();
        u.congestion_points = points.into_iter().map(|(e, s, end, m, d, i, c)| {
            // the point's range is ordered and holds its connections' ranges.
            let end = end.map(|x| x.max(s));
            let c = c.into_iter().map(|c| PortfolioConnection { start_period: s, end_period: end, ..c }).collect();
            DsoCongestionPoint { entity_address: e, start_period: s, end_period: end, mutex_offers_supported: m, day_ahead_redispatch_by: d, intraday_redispatch_by: i, connections: c }
        }).collect();
        round_trip(&u.into(), Role::Dso)?;
    }

    #[test]
    fn dso_portfolio_query_response_round_trips(point in proptest::option::of((address(), proptest::collection::vec((address(), proptest::option::of("[a-z]{2,6}")), 1..4)))) {
        let cp = point.map(|(e, c)| QueriedCongestionPoint { entity_address: e, connections: c.into_iter().map(|(e, d)| QueriedConnection { entity_address: e, agr_domain: d.map(|d| format!("{d}.example").parse().unwrap()) }).collect() });
        round_trip(&dso_portfolio_query().reply(Reply::accepted(id(2), now()), cp).into(), Role::Cro)?;
    }

    #[test]
    fn metering_round_trips(starts in proptest::collection::btree_set(1i64..=96, 1..20), m in -1_000_000_000i64..1_000_000_000, scale in 0u32..6, rev in any::<i64>()) {
        let mut x = metering();
        x.revision = rev;
        x.profiles[0].isps = starts.into_iter().map(|start| MeteringIsp { start, value: rust_decimal::Decimal::new(m, scale) }).collect();
        round_trip(&x.into(), Role::Agr)?;
    }

    #[test]
    fn simple_new_types_round_trip(n in 1u8..=255, t in 0i64..2_000_000_000, rejected in any::<bool>()) {
        let at = uftp::jiff::Timestamp::from_second(t).unwrap();
        let r = if rejected { Reply::rejected(id(n), at, "Unauthorized") } else { Reply::accepted(id(n), at) };
        let mut q = agr_portfolio_query();
        q.meta.timestamp = at;
        let mut d = dso_portfolio_query();
        d.meta.message_id = id(n);
        round_trip(&q.clone().into(), Role::Agr)?;
        round_trip(&d.clone().into(), Role::Dso)?;
        round_trip(&agr_portfolio_update().reply(r.clone()).into(), Role::Cro)?;
        round_trip(&dso_portfolio_update().reply(r.clone()).into(), Role::Cro)?;
        round_trip(&metering().reply(r).into(), Role::Dso)?;
    }
}

#[test]
fn ss12_dso_portfolio_update_response_uses_the_misnamed_attribute() {
    let r = dso_portfolio_update().reply(Reply::accepted(id(2), now()));
    let xml = Message::from(r).encode().unwrap();
    assert!(
        xml.contains(r#"DSOPortfolioUpdateResponseMessageID=""#),
        "{xml}"
    );
}

#[test]
fn ss18_rejected_query_response_has_no_view_and_xsd_refuses_it() {
    // SS-18: the XSD requires a DSO-View even in a rejection. This crate writes none and
    // reads it back; xmllint, the independent voter, refuses exactly this case.
    let q = agr_portfolio_query();
    let rejected = q.reply(Reply::rejected(id(2), now(), "Unauthorized"), Vec::new());
    let xml = Message::from(rejected.clone()).encode().unwrap();
    if let Some(valid) = xmllint(&xml) {
        assert!(!valid, "the 3.1.0 XSD was expected to refuse:\n{xml}");
    }
    let doc = seal(&rejected.clone().into(), Role::Cro, &cro_key())
        .unwrap()
        .to_xml();
    assert_eq!(
        open(doc.as_bytes(), &OpenOptions::default(), lookup)
            .unwrap()
            .into_message(),
        Message::from(rejected)
    );
    // An accepted response without views is still refused.
    let accepted = q.reply(Reply::accepted(id(2), now()), Vec::new());
    assert!(Message::from(accepted).encode().is_err());
}

#[test]
fn sequence_order_in_dso_view_is_binding() {
    let r = agr_portfolio_query().reply(Reply::accepted(id(2), now()), dso_views());
    let xml = Message::from(r).encode().unwrap();
    // Move the trailing <Connection> of the DSO-View in front of <DSO-Portfolio>.
    let conn = r#"<Connection EntityAddress="ean.871685900000000002"/>"#;
    let swapped = xml
        .replacen(conn, "", 1)
        .replacen("<DSO-View>", &format!("<DSO-View>{conn}"), 1);
    assert_ne!(xml, swapped);
    let doc = seal_raw(&swapped, CRO, "CRO");
    let e = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
    assert_eq!(e.http_status(), 400, "{e}");
    assert!(e.message().contains("must come before"), "{e}");
}

#[test]
fn metering_rules() {
    let mut m = metering();
    m.profiles[0].isps.push(MeteringIsp {
        start: 97,
        value: 1.into(),
    });
    let e = Message::from(m).encode().unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::IspsOutOfBounds), "{e}");

    let mut m = metering();
    m.profiles[0].isps.push(MeteringIsp {
        start: 1,
        value: 1.into(),
    });
    assert_eq!(
        Message::from(m).encode().unwrap_err().reason(),
        Some(&RejectionReason::IspConflict)
    );

    let mut m = metering();
    m.profiles[1].unit = MeteringUnit::Kw;
    let e = Message::from(m).encode().unwrap_err();
    assert_eq!(e.location(), Some("Metering/Profile[2]/@Unit"), "{e}");

    // On the spring DST day ISP 93 does not exist.
    let mut m = metering();
    m.period = date("2026-03-29");
    m.profiles[0].isps = vec![MeteringIsp {
        start: 93,
        value: 0.into(),
    }];
    assert!(Message::from(m).encode().is_err());
}

#[test]
fn every_type_is_sealed_only_by_its_senders() {
    let mut refused = 0;
    for (m, _) in all_messages() {
        for role in [Role::Agr, Role::Cro, Role::Dso] {
            let r = seal(&m, role, &key_for(role));
            if m.allowed_senders().contains(&role) {
                assert!(r.is_ok(), "{} by {role}: {r:?}", m.type_name());
            } else {
                let e = r.unwrap_err();
                assert!(
                    e.message().contains(m.type_name()) && e.message().contains(role.as_str()),
                    "{e}"
                );
                refused += 1;
            }
        }
    }
    // 2 types any role may send, 24 with one sender each: 24 × 2 refusals.
    assert_eq!(refused, 48);
    let e = seal(&dso_portfolio_update().into(), Role::Agr, &agr_key()).unwrap_err();
    assert_eq!(
        e.message(),
        "The AGR role may not send a DSOPortfolioUpdate."
    );
}

// the constructors write the specification's defaults.
#[test]
fn constructors_write_the_specification_defaults() {
    let meta = Metadata::new(DSO.parse().unwrap(), AGR.parse().unwrap(), now(), id(7));
    assert_eq!(meta.conversation_id, id(7));
    assert_eq!(meta.clone().in_conversation(id(1)).conversation_id, id(1));

    let header = FlexHeader::new(
        meta,
        "Europe/Amsterdam".parse().unwrap(),
        "2026-12-01".parse().unwrap(),
        "ean.871685900012636543".parse().unwrap(),
    );
    assert_eq!(
        header
            .clone()
            .with_isp_duration(IspDuration::from_minutes(30).unwrap())
            .isp_duration,
        IspDuration::from_minutes(30).unwrap()
    );
    let isps = vec![
        FlexRequestIsp::requested(IspSpan::new(69, 8).unwrap(), -500_000, 0),
        FlexRequestIsp::available(IspSpan::new(77, 4).unwrap(), -100_000, 100_000),
    ];
    let request = FlexRequest::new(header, "2026-11-30T18:00:00Z".parse().unwrap(), isps);
    let xml = Message::from(request).encode().unwrap();
    assert!(
        xml.contains(r#"ConversationID="07070707-0707-0707-0707-070707070707""#),
        "{xml}"
    );
    assert!(xml.contains(r#"ISP-Duration="PT15M""#), "{xml}");
    assert!(xml.contains(r#"Revision="1""#), "{xml}");
    assert!(
        !xml.contains("ContractID") && !xml.contains("ServiceType"),
        "{xml}"
    );
    assert!(xml.contains(r#"Disposition="Requested""#), "{xml}");
    assert!(xml.contains(r#"Disposition="Available""#), "{xml}");
    if let Some(valid) = xmllint(&xml) {
        assert!(valid, "{xml}");
    }
}

#[test]
fn try_into_gives_the_type_or_hands_the_message_back() {
    for (m, _) in all_messages() {
        let name = m.type_name();
        match FlexRequest::try_from(m.clone()) {
            Ok(r) => assert_eq!(Message::from(r), m),
            Err(e) => {
                assert_eq!(*e.message, m);
                assert_eq!(
                    e.to_string(),
                    format!("Expected a FlexRequest, got a {name}.")
                );
            }
        }
    }
}

// the generic reply must never hand out a
// response that cannot be sealed.
#[test]
fn every_generic_reply_encodes() {
    // edges-and-ergonomics/SR-005: the fuzz oracle, as a deterministic test.
    for (m, _) in all_messages() {
        for reply in [
            Reply::accepted(id(90), now()),
            Reply::rejected(id(91), now(), RejectionReason::InvalidMessage),
        ] {
            if let Some(response) = m.reply(reply) {
                let xml = response
                    .encode()
                    .unwrap_or_else(|e| panic!("{} → {e}", m.type_name()));
                // SS-18: the XSD cannot express a rejected query response; we write it
                // without the DSO-View it requires.
                let ss18 = response.type_name() == "AGRPortfolioQueryResponse";
                if let Some(valid) = xmllint(&xml) {
                    assert_eq!(valid, !ss18, "{xml}");
                }
            }
        }
    }
}
