//! What a value mapper does without the `cs1` feature: build the trade from request to
//! settlement, check it, and encode each message. Runs in every feature set.

mod common;

use common::*;
use uftp::jiff::Timestamp;
use uftp::*;

fn at(s: &str) -> Timestamp {
    s.parse().unwrap()
}

#[test]
fn a_partially_ordered_trade_settles_without_signing() {
    let request = flex_request();
    let offer = request.offer(
        id(3),
        at("2026-11-30T12:05:00Z"),
        at("2026-11-30T16:00:00Z"),
        Currency::EUR,
        vec![
            OfferOption::new(
                "A",
                "95.00".parse().unwrap(),
                vec![PowerIsp {
                    span: span(69, 8),
                    power: -300_000,
                }],
            )
            .with_min_activation_factor("0.50".parse().unwrap()),
        ],
    );
    offer.check_against(&request, now()).unwrap();
    let order = offer
        .order(
            None,
            "0.80".parse().unwrap(),
            id(5),
            at("2026-11-30T12:10:00Z"),
            "ORD-1",
        )
        .unwrap();
    order.check_against(&offer, now()).unwrap();

    let isp = SettlementIsp {
        span: span(69, 8),
        baseline_power: 400_000,
        ordered_flex_power: -240_000,
        actual_power: 160_000,
        delivered_flex_power: -240_000,
        power_deficiency: 0,
    };
    let item = order.settlement(vec![isp]);
    assert_eq!(item.price.to_string(), "76.00");
    let mut settlement = FlexSettlement::new(
        meta(DSO, AGR, 9),
        date("2026-12-01"),
        date("2026-12-31"),
        Currency::EUR,
        vec![item],
    );
    settlement.contract_settlements = flex_settlement().contract_settlements;
    let statuses = settlement.check_against([&order]).unwrap();
    assert_eq!(statuses[0].disposition, AcceptedDisputed::Accepted);

    for m in [
        Message::from(request),
        offer.clone().into(),
        order.into(),
        settlement.into(),
        offer.revoke(id(7), at("2026-11-30T13:00:00Z")).into(),
    ] {
        let xml = m.encode().unwrap();
        assert!(xsd_valid(&xml), "{}: {xml}", m.type_name());
    }
}
