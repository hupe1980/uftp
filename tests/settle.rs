//! The settle phase: the DSO builds a settlement from its orders, the aggregator checks it
//! against the orders it accepted (UFTP §3.10.1, §4.2.28–29).

mod common;

use common::*;
use std::fmt::Write as _;

use proptest::prelude::*;
use uftp::*;

/// ORD-1: dso.example → agr.example, 2026-12-01, ISPs 69–76 at −300 000 W, 95.00 EUR.
fn order(reference: &str, period: &str) -> FlexOrder {
    let mut o = flex_order();
    o.header = header(DSO, AGR, 5, period);
    o.isps = vec![PowerIsp {
        span: span(69, 8),
        power: -300_000,
    }];
    o.price = "95.00".parse().unwrap();
    o.order_reference = reference.into();
    o
}

fn isp(start: u32, duration: u32, ordered: i64) -> SettlementIsp {
    SettlementIsp {
        span: span(start, duration),
        baseline_power: 400_000,
        ordered_flex_power: ordered,
        actual_power: 120_000,
        delivered_flex_power: -280_000,
        power_deficiency: -20_000,
    }
}

fn settlement(items: Vec<FlexOrderSettlement>) -> FlexSettlement {
    FlexSettlement::new(
        meta(DSO, AGR, 9),
        date("2026-12-01"),
        date("2026-12-31"),
        Currency::EUR,
        items,
    )
}

fn as_settled(o: &FlexOrder) -> FlexOrderSettlement {
    o.settlement(vec![isp(69, 8, -300_000)])
}

/// The one status for `item`, checked against ORD-1 when it names ORD-1 and against no
/// order otherwise (so ORD-1 is never missing), in a settlement in `currency`.
fn status_in(item: FlexOrderSettlement, currency: Currency) -> FlexOrderSettlementStatus {
    let ord1 = order("ORD-1", "2026-12-01");
    let orders: Vec<&FlexOrder> = if item.order_reference.as_deref() == Some("ORD-1") {
        vec![&ord1]
    } else {
        vec![]
    };
    let mut s = settlement(vec![item]);
    s.currency = currency;
    let statuses = s.check_against(orders).unwrap();
    assert_eq!(statuses.len(), 1);
    statuses.into_iter().next().unwrap()
}

fn status(item: FlexOrderSettlement) -> FlexOrderSettlementStatus {
    status_in(item, Currency::EUR)
}

fn reason(item: FlexOrderSettlement) -> String {
    let s = status(item);
    assert_eq!(s.disposition, AcceptedDisputed::Disputed, "{s:?}");
    s.dispute_reason.unwrap()
}

// ---- User Story 2: the DSO builds a settlement -----------------------------------------

#[test]
fn an_order_settles_with_its_own_references_and_price() {
    let mut o = order("ORD-1", "2026-12-01");
    o.contract_id = Some("C-7".into());
    o.d_prognosis_message_id = Some(id(4));
    let s = as_settled(&o);
    assert_eq!(s.order_reference.as_deref(), Some("ORD-1"));
    assert_eq!(s.period, o.header.period);
    assert_eq!(s.congestion_point, o.header.congestion_point);
    assert_eq!(s.contract_id.as_deref(), Some("C-7"));
    assert_eq!(s.d_prognosis_message_id, Some(id(4)));
    assert_eq!(s.baseline_reference, o.baseline_reference);
    assert_eq!(s.price, o.price);
    assert_eq!(s.penalty, Amount::ZERO);
    assert_eq!(s.net_settlement, o.price);
}

#[test]
fn an_item_without_an_order_has_the_same_defaults() {
    let s = FlexOrderSettlement::new(
        "ORD-9",
        date("2026-12-02"),
        ea("ean.871685900012636543"),
        "12.5".parse().unwrap(),
        vec![],
    );
    assert_eq!(s.order_reference.as_deref(), Some("ORD-9"));
    assert_eq!(
        (
            s.contract_id,
            s.d_prognosis_message_id,
            s.baseline_reference
        ),
        (None, None, None)
    );
    assert_eq!(s.penalty, Amount::ZERO);
    assert_eq!(s.net_settlement.to_string(), "12.5");
}

#[test]
fn a_penalty_is_deducted_from_the_price() {
    let s = as_settled(&order("ORD-1", "2026-12-01"))
        .with_penalty("11.00".parse().unwrap())
        .unwrap();
    assert_eq!(s.penalty.to_string(), "11.00");
    assert_eq!(s.net_settlement.to_string(), "84.00");
    // Out of range: the item is left as it was, and the caller learns why.
    let huge = Amount::new(uftp_decimal("-79228162514264337593543950335")).unwrap();
    let mut max = as_settled(&order("ORD-1", "2026-12-01"));
    max.price = Amount::new(uftp_decimal("79228162514264337593543950335")).unwrap();
    assert!(max.with_penalty(huge).is_err());
}

fn uftp_decimal(s: &str) -> rust_decimal::Decimal {
    s.parse().unwrap()
}

#[cfg(feature = "cs1")]
#[test]
fn a_settlement_is_accepted_and_seals_once_it_has_a_contract_settlement() {
    let mut s = settlement(vec![as_settled(&order("ORD-1", "2026-12-01"))]);
    assert_eq!(s.result, AcceptedRejected::Accepted);
    assert_eq!(s.rejection_reason, None);
    assert_eq!(s.contract_settlements, vec![]);
    // SS-02: the 3.1.0 XSD requires a ContractSettlement.
    let m = Message::from(s.clone());
    assert!(seal(&m, Role::Dso, &dso_key()).is_err());
    s.contract_settlements = flex_settlement().contract_settlements;
    let m = Message::from(s);
    let doc = seal(&m, Role::Dso, &dso_key()).unwrap().to_xml();
    let opened = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap();
    assert_eq!(opened.into_message(), m);
}

#[test]
fn an_offer_option_is_fully_activated_by_default() {
    let o = OfferOption::new(
        "A",
        "180.00".parse().unwrap(),
        vec![PowerIsp {
            span: span(69, 8),
            power: -500_000,
        }],
    );
    assert_eq!(o.min_activation_factor, ActivationFactor::FULL);
    assert_eq!(o.option_reference, "A");
}

#[test]
fn a_settlement_built_from_an_order_is_accepted_against_it() {
    let o = order("ORD-1", "2026-12-01");
    let statuses = settlement(vec![as_settled(&o)])
        .check_against([&o])
        .unwrap();
    assert_eq!(statuses, vec![as_settled(&o).accept()]);
}

// ---- User Story 1: the aggregator checks a settlement ----------------------------------

#[test]
fn an_unsettled_order_of_the_period_rejects_the_settlement() {
    // settle-phase/SR-002
    let one = order("ORD-1", "2026-12-01");
    let two = order("ORD-2", "2026-12-02");
    let s = settlement(vec![as_settled(&one)]);
    let e = s.check_against([&one, &two]).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::MissingSettlementItems));
    assert_eq!(
        e.to_string(),
        "FlexSettlement: Missing Settlement Items: Order `ORD-2` of 2026-12-02 is not settled. [UFTP §3.10.1]"
    );
}

#[cfg(feature = "cs1")]
#[test]
fn a_missing_item_is_answered_with_a_rejected_response() {
    let one = order("ORD-1", "2026-12-01");
    let two = order("ORD-2", "2026-12-02");
    let mut s = settlement(vec![as_settled(&one)]);
    s.contract_settlements = flex_settlement().contract_settlements;
    let doc = seal(&s.clone().into(), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    let opened = open(
        doc.as_bytes(),
        &OpenOptions::for_recipient(AGR.parse().unwrap()),
        lookup,
    )
    .unwrap();
    let e = s.check_against([&one, &two]).unwrap_err();
    let answer = opened.reject(e).response(id(10), now()).unwrap();
    let r: FlexSettlementResponse = answer.try_into().unwrap();
    assert_eq!(r.header().result(), AcceptedRejected::Rejected);
    assert!(
        r.header()
            .rejection_reason()
            .unwrap()
            .contains("Missing Settlement Items")
    );
}

#[test]
fn orders_outside_the_period_or_between_other_parties_are_not_expected() {
    // settle-phase/SR-001
    let one = order("ORD-1", "2026-12-01");
    let january = order("ORD-2", "2027-01-01");
    let mut elsewhere = order("ORD-3", "2026-12-01");
    elsewhere.header.meta = meta("other-dso.example", AGR, 6);
    let mut to_other = order("ORD-4", "2026-12-01");
    to_other.header.meta = meta(DSO, "other-agr.example", 6);
    let statuses = settlement(vec![as_settled(&one)])
        .check_against([&one, &january, &elsewhere, &to_other])
        .unwrap();
    assert_eq!(statuses, vec![as_settled(&one).accept()]);
}

#[test]
fn another_dsos_order_with_the_same_reference_is_not_matched_or_quoted() {
    // settle-phase/SR-001: OrderReferences are chosen per DSO and collide.
    let mut theirs = order("ORD-1", "2026-12-01");
    theirs.header.meta = meta("other-dso.example", AGR, 6);
    theirs.price = "7777.77".parse().unwrap();
    let s = settlement(vec![as_settled(&order("ORD-1", "2026-12-01"))]);
    let statuses = s.check_against([&theirs]).unwrap();
    let r = statuses[0].dispute_reason.as_deref().unwrap();
    assert!(r.starts_with("No accepted order `ORD-1`"), "{r}");
    assert!(!r.contains("7777") && !r.contains("other-dso"), "{r}");
}

#[test]
fn an_order_reference_is_never_matched_against_a_message_id() {
    // settle-phase/SR-001, SH-10
    let mut o = order("ORD-1", "2026-12-01");
    o.header.meta.message_id = id(42);
    let mut item = as_settled(&o);
    item.order_reference = Some(id(42).to_string());
    let s = settlement(vec![item, as_settled(&o)]);
    let statuses = s.check_against([&o]).unwrap();
    assert_eq!(statuses[0].disposition, AcceptedDisputed::Disputed);
    assert_eq!(statuses[1].disposition, AcceptedDisputed::Accepted);
}

#[test]
fn the_first_of_two_orders_with_one_reference_is_used() {
    let first = order("ORD-1", "2026-12-01");
    let mut second = order("ORD-1", "2026-12-01");
    second.price = "1".parse().unwrap();
    let s = settlement(vec![as_settled(&first)]);
    assert_eq!(
        s.check_against([&first, &second]).unwrap()[0].disposition,
        AcceptedDisputed::Accepted
    );
}

#[test]
fn an_item_settled_twice_is_disputed_the_second_time() {
    let o = order("ORD-1", "2026-12-01");
    let statuses = settlement(vec![as_settled(&o), as_settled(&o)])
        .check_against([&o])
        .unwrap();
    assert_eq!(statuses[0].disposition, AcceptedDisputed::Accepted);
    assert_eq!(
        statuses[1].dispute_reason.as_deref(),
        Some("Order `ORD-1` is settled twice.")
    );
}

#[test]
fn an_all_disputed_settlement_is_still_answered_accepted() {
    // §4.2.29: a disagreement is a dispute, not a rejection.
    let mut item = as_settled(&order("ORD-1", "2026-12-01"));
    item.price = "1".parse().unwrap();
    let s = settlement(vec![item]);
    let statuses = s.check_against([&order("ORD-1", "2026-12-01")]).unwrap();
    let r = s.reply(Reply::accepted(id(10), now()), statuses);
    assert_eq!(r.header().result(), AcceptedRejected::Accepted);
    assert_eq!(r.statuses[0].disposition, AcceptedDisputed::Disputed);
}

#[test]
fn a_partial_activation_settles_the_scaled_power_to_the_watt() {
    // settle-phase/SR-002
    let mut o = order("ORD-1", "2026-12-01");
    o.activation_factor = "0.5".parse().unwrap();
    let check = |o: &FlexOrder, ordered: i64| {
        settlement(vec![o.settlement(vec![isp(69, 8, ordered)])])
            .check_against([o])
            .unwrap()
            .remove(0)
            .disposition
    };
    assert_eq!(check(&o, -150_000), AcceptedDisputed::Accepted);
    assert_eq!(check(&o, -160_000), AcceptedDisputed::Disputed);
    assert_eq!(check(&o, -150_001), AcceptedDisputed::Disputed);
    // An odd product: either neighbouring watt.
    o.isps[0].power = -300_001;
    assert_eq!(check(&o, -150_000), AcceptedDisputed::Accepted);
    assert_eq!(check(&o, -150_001), AcceptedDisputed::Accepted);
    assert_eq!(check(&o, -149_999), AcceptedDisputed::Disputed);
    let disputed = settlement(vec![o.settlement(vec![isp(69, 8, -160_000)])])
        .check_against([&o])
        .unwrap()
        .remove(0);
    assert_eq!(
        disputed.dispute_reason.as_deref(),
        Some(
            "OrderedFlexPower at ISP 69 is -160000 W; order `ORD-1` ordered -150000.5 W (-300001 W × 0.50)."
        )
    );
}

#[test]
fn a_partial_activation_settles_the_scaled_price() {
    // lean-core/SR-001, SS-26: §2.4.4 "the settlement price is set to 80% of the original".
    let mut o = order("ORD-1", "2026-12-01");
    o.activation_factor = "0.80".parse().unwrap();
    let item = o.settlement(vec![isp(69, 8, -240_000)]);
    assert_eq!(item.price.to_string(), "76.00");
    assert_eq!(item.net_settlement, item.price);
    // No ISPs: only the price is compared.
    let check = |o: &FlexOrder, price: &str| {
        let mut item = o.settlement(vec![]);
        item.price = price.parse().unwrap();
        item.net_settlement = item.price;
        settlement(vec![item]).check_against([o]).unwrap().remove(0)
    };
    assert_eq!(check(&o, "76.00").disposition, AcceptedDisputed::Accepted);
    assert_eq!(
        check(&o, "95.00").dispute_reason.as_deref(),
        Some("Price 95.00 is not order `ORD-1`'s 95.00 × 0.80 = 76.00.")
    );
    // A product with six digits: either neighbouring 0.0001 step, nothing further.
    o.price = "12.3457".parse().unwrap();
    o.activation_factor = "0.33".parse().unwrap();
    assert_eq!(o.settlement(vec![]).price.to_string(), "4.0741");
    for (price, ok) in [
        ("4.0740", true),
        ("4.0741", true),
        ("4.0739", false),
        ("4.0742", false),
    ] {
        let d = check(&o, price).disposition;
        assert_eq!(d == AcceptedDisputed::Accepted, ok, "{price}: {d:?}");
    }
    // Exactly one step off an exact product is too far.
    o.price = "10.00".parse().unwrap();
    o.activation_factor = "0.50".parse().unwrap();
    assert_eq!(check(&o, "5.0000").disposition, AcceptedDisputed::Accepted);
    assert_eq!(check(&o, "5.0001").disposition, AcceptedDisputed::Disputed);
    // A penalty comes off the scaled price.
    o.price = "95.00".parse().unwrap();
    o.activation_factor = "0.80".parse().unwrap();
    let penalised = o
        .settlement(vec![isp(69, 8, -240_000)])
        .with_penalty("6.00".parse().unwrap())
        .unwrap();
    assert_eq!(penalised.net_settlement.to_string(), "70.00");
    let s = settlement(vec![penalised]).check_against([&o]).unwrap();
    assert_eq!(s[0].disposition, AcceptedDisputed::Accepted, "{s:?}");
}

#[test]
fn a_full_activation_compares_the_price_as_before() {
    let mut item = as_settled(&order("ORD-1", "2026-12-01"));
    assert_eq!(item.price.to_string(), "95.00");
    item.price = "94.9999".parse().unwrap();
    item.net_settlement = item.price;
    assert_eq!(reason(item), "Price 94.9999 is not order `ORD-1`'s 95.00.");
}

#[test]
fn ordered_power_is_compared_isp_by_isp_whatever_the_spans() {
    let mut o = order("ORD-1", "2026-12-01");
    o.isps = vec![
        PowerIsp {
            span: span(69, 4),
            power: -300_000,
        },
        PowerIsp {
            span: span(73, 4),
            power: -200_000,
        },
    ];
    let check = |isps: Vec<SettlementIsp>| {
        settlement(vec![o.settlement(isps)])
            .check_against([&o])
            .unwrap()
            .remove(0)
    };
    // Split differently from the order, each part matching.
    let ok = check(vec![
        isp(69, 2, -300_000),
        isp(71, 2, -300_000),
        isp(73, 4, -200_000),
    ]);
    assert_eq!(ok.disposition, AcceptedDisputed::Accepted);
    // One span over both elements cannot carry both powers.
    let both = check(vec![isp(69, 8, -300_000)]);
    assert_eq!(
        both.dispute_reason.as_deref(),
        Some("OrderedFlexPower at ISP 73 is -300000 W; order `ORD-1` ordered -200000 W.")
    );
    // An order ISP the settlement leaves out is not a dispute.
    let partial = check(vec![isp(69, 4, -300_000)]);
    assert_eq!(partial.disposition, AcceptedDisputed::Accepted);
}

#[test]
fn a_span_at_the_end_of_the_isp_range_does_not_overflow() {
    let mut o = order("ORD-1", "2026-12-01");
    o.isps = vec![PowerIsp {
        span: IspSpan::new(u32::MAX - 1, 2).unwrap(),
        power: -1,
    }];
    let item = o.settlement(vec![SettlementIsp {
        span: IspSpan::new(u32::MAX - 1, 2).unwrap(),
        ..isp(1, 1, -1)
    }]);
    assert_eq!(
        settlement(vec![item]).check_against([&o]).unwrap()[0].disposition,
        AcceptedDisputed::Accepted
    );
}

#[test]
fn every_dispute_names_the_first_difference() {
    // settle-phase/SR-002: one row per condition, pinned by snapshot.
    let base = || as_settled(&order("ORD-1", "2026-12-01"));
    let mut rows: Vec<(&str, FlexOrderSettlement, Option<Currency>)> = Vec::new();
    let mut s = base();
    s.order_reference = None;
    rows.push(("no reference", s, None));
    let mut s = base();
    s.order_reference = Some("ORD-9".into());
    rows.push(("unknown order", s, None));
    let mut s = base();
    s.period = date("2026-12-02");
    rows.push(("period", s, None));
    let mut s = base();
    s.congestion_point = ea("ean.871685900012636544");
    rows.push(("congestion point", s, None));
    rows.push(("currency", base(), Some("USD".parse().unwrap())));
    let mut s = base();
    s.price = "90".parse().unwrap();
    s.net_settlement = s.price;
    rows.push(("price", s, None));
    let mut s = base();
    s.penalty = "-11".parse().unwrap();
    s.net_settlement = "84".parse().unwrap();
    rows.push(("net (the §2.6.2 table's negative penalty)", s, None));
    let mut s = base();
    s.isps = vec![isp(69, 9, -300_000)];
    rows.push(("ISP outside the order", s, None));
    let mut s = base();
    s.isps = vec![isp(69, 8, -310_000)];
    rows.push(("ordered power", s, None));
    let mut table = String::new();
    for (name, item, currency) in rows {
        let status = status_in(item, currency.unwrap_or(Currency::EUR));
        assert_eq!(status.disposition, AcceptedDisputed::Disputed, "{name}");
        writeln!(table, "{name}: {}", status.dispute_reason.unwrap()).unwrap();
    }
    insta::assert_snapshot!(table);
}

#[test]
fn the_aggregator_can_dispute_or_accept_an_item_itself() {
    let item = as_settled(&order("ORD-1", "2026-12-01"));
    let d = item.dispute("Our meter reads 30 kW more.");
    assert_eq!(d.order_reference.as_deref(), Some("ORD-1"));
    assert_eq!(d.disposition, AcceptedDisputed::Disputed);
    assert_eq!(
        d.dispute_reason.as_deref(),
        Some("Our meter reads 30 kW more.")
    );
    let a = item.accept();
    assert_eq!(
        (a.disposition, a.dispute_reason),
        (AcceptedDisputed::Accepted, None)
    );
}

#[test]
fn a_reason_quoting_a_hostile_reference_stays_one_short_line() {
    // settle-phase/SR-003
    let hostile = format!("ORD\n{}", "\u{202e}".repeat(10_000));
    let mut item = as_settled(&order("ORD-1", "2026-12-01"));
    item.order_reference = Some(hostile);
    let r = reason(item);
    assert!(r.len() <= 512, "{} bytes", r.len());
    assert!(!r.contains(['\n', '\r', '\u{202e}']), "{r:?}");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn every_reason_is_one_line_of_at_most_512_bytes(
        reference in prop_oneof![any::<String>(), "ORD-1".prop_map(String::from)],
        point in any::<String>(),
        price in -1_000_000i64..1_000_000,
        penalty in -1_000_000i64..1_000_000,
        net in -1_000_000i64..1_000_000,
        start in 1u32..200,
        duration in 1u32..20,
        ordered in any::<i64>(),
        period in 1i8..=31,
    ) {
        // settle-phase/SR-003
        let mut item = as_settled(&order("ORD-1", "2026-12-01"));
        item.order_reference = Some(reference);
        if let Ok(p) = point.parse() { item.congestion_point = p; }
        item.price = Amount::new(rust_decimal::Decimal::new(price, 2)).unwrap();
        item.penalty = Amount::new(rust_decimal::Decimal::new(penalty, 2)).unwrap();
        item.net_settlement = Amount::new(rust_decimal::Decimal::new(net, 2)).unwrap();
        item.period = uftp::jiff::civil::date(2026, 12, period);
        item.isps = vec![isp(start, duration, ordered)];
        let s = status(item);
        if let Some(r) = s.dispute_reason {
            prop_assert!(r.len() <= 512, "{} bytes", r.len());
            prop_assert!(!r.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{85}']), "{r:?}");
        }
    }
    #[test]
    fn a_settlement_built_from_any_partial_order_is_accepted(
        factor in 1i64..=100,
        price in -10_000_000i64..10_000_000,
        scale in 0u32..=4,
        power in -10_000_000i64..10_000_000,
    ) {
        // lean-core/SC-002: FlexOrder::settlement and check_against agree on SS-26.
        let mut o = order("ORD-1", "2026-12-01");
        o.activation_factor = ActivationFactor::new(rust_decimal::Decimal::new(factor, 2)).unwrap();
        o.price = Amount::new(rust_decimal::Decimal::new(price, scale)).unwrap();
        o.isps[0].power = power;
        let ordered = (rust_decimal::Decimal::from(power) * o.activation_factor.value()).round();
        let ordered = i64::try_from(ordered).unwrap();
        let item = o.settlement(vec![isp(69, 8, ordered)]);
        prop_assert!(item.price.value().scale() >= scale.min(4));
        let s = settlement(vec![item]).check_against([&o]).unwrap();
        prop_assert_eq!(s[0].disposition, AcceptedDisputed::Accepted, "{:?}", s[0]);
    }
}
