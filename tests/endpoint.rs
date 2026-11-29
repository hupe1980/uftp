//! `Endpoint`: one receive pipeline, in the order the specification needs .
#![cfg(feature = "cs1")]

mod common;

use common::*;
use uftp::jiff::SignedDuration;
use uftp::*;

fn endpoint() -> Endpoint {
    // One endpoint for both sides, so offers (to the DSO) and requests (to the AGR) arrive.
    Endpoint::new(
        OpenOptions::for_recipient(AGR.parse().unwrap()).also_for(DSO.parse().unwrap()),
        SignedDuration::from_mins(15),
    )
    .with_market(Market {
        isp_duration: IspDuration::PT15M,
        time_zone: "Europe/Amsterdam".parse().unwrap(),
    })
}

fn sealed(m: impl Into<Message>, role: Role) -> String {
    seal(&m.into(), role, &key_for(role)).unwrap().to_xml()
}

fn reason(r: Result<Opened, Rejection>) -> Option<RejectionReason> {
    r.expect_err("a refusal").reason().cloned()
}

fn london() -> FlexRequest {
    let mut r = flex_request();
    r.header.time_zone = "Europe/London".parse().unwrap();
    r
}

#[test]
fn a_valid_message_passes_every_stage() {
    let doc = sealed(flex_request(), Role::Dso);
    let opened = endpoint().receive(doc.as_bytes(), now(), lookup).unwrap();
    assert_eq!(opened.message(), &Message::from(flex_request()));
}

#[test]
fn each_stage_refuses_with_its_own_reason() {
    // endpoint/SR-002: one case per stage.
    let mut e = endpoint();
    let tampered = sealed(flex_request(), Role::Dso).replace("Body=\"", "Body=\"AAAA");
    assert_eq!(
        e.receive(tampered.as_bytes(), now(), lookup)
            .unwrap_err()
            .kind(),
        RejectKind::Signature
    );

    // Market, answered with a Rejected response.
    let r = e.receive(sealed(london(), Role::Dso).as_bytes(), now(), lookup);
    let rejection = r.unwrap_err();
    assert_eq!(rejection.reason(), Some(&RejectionReason::TimeZoneRejected));
    assert!(
        rejection.response(id(90), now()).is_some(),
        "the bounce is attached"
    );

    // Time: the offer expires at 16:00Z.
    let offer = flex_offer();
    let later = offer
        .expiration
        .checked_add(SignedDuration::from_secs(1))
        .unwrap();
    let r = e.receive(sealed(offer, Role::Agr).as_bytes(), later, lookup);
    assert_eq!(reason(r), Some(RejectionReason::ExpirationOutOfBounds));

    // Replay.
    let doc = sealed(flex_request(), Role::Dso);
    e.receive(doc.as_bytes(), now(), lookup).unwrap();
    let again = e.receive(doc.as_bytes(), now(), lookup);
    assert_eq!(reason(again), Some(RejectionReason::AlreadySubmitted));
}

#[test]
fn without_a_market_no_market_rule_applies() {
    let mut e = Endpoint::new(OpenOptions::default(), SignedDuration::from_mins(15));
    e.receive(sealed(london(), Role::Dso).as_bytes(), now(), lookup)
        .unwrap();
}

#[test]
fn a_refused_message_does_not_block_its_correction() {
    // endpoint/SR-001
    let mut e = endpoint();
    let wrong = sealed(london(), Role::Dso);
    assert_eq!(
        reason(e.receive(wrong.as_bytes(), now(), lookup)),
        Some(RejectionReason::TimeZoneRejected)
    );
    // The identical bytes again: the same rule, not Already Submitted.
    assert_eq!(
        reason(e.receive(wrong.as_bytes(), now(), lookup)),
        Some(RejectionReason::TimeZoneRejected)
    );
    // The correction, with the same MessageID, is judged afresh and accepted.
    let fixed = flex_request();
    assert_eq!(
        fixed.header.meta.message_id,
        london().header.meta.message_id
    );
    e.receive(sealed(fixed, Role::Dso).as_bytes(), now(), lookup)
        .unwrap();
}

#[test]
fn a_full_quota_is_429_and_remembers_nothing() {
    let mut e = endpoint().with_replay_capacity(1);
    e.receive(sealed(flex_request(), Role::Dso).as_bytes(), now(), lookup)
        .unwrap();
    let mut other = flex_request();
    other.header.meta.message_id = id(77);
    let r = e.receive(sealed(other, Role::Dso).as_bytes(), now(), lookup);
    let rejection = r.unwrap_err();
    assert_eq!(rejection.kind(), RejectKind::RateLimited);
    assert!(rejection.retry_after().is_some());
}

#[test]
fn options_are_readable() {
    let e = endpoint();
    assert_eq!(
        e.options().recipients,
        vec![
            AGR.parse::<InternetDomain>().unwrap(),
            DSO.parse::<InternetDomain>().unwrap()
        ]
    );
}
