//! The receive side answers the way UFTP 3.1.0 App. 4 §4 and §3.5 say: transport errors
//! before the message is trusted, Rejected responses after. Tests are marked with the
//! requirement they enforce (`complete-protocol/SR-…`).
#![cfg(feature = "cs1")]

mod common;

use common::*;
use proptest::prelude::*;
use uftp::jiff::SignedDuration;
use uftp::*;

fn conflicting_request() -> FlexRequest {
    let mut r = flex_request();
    r.isps.push(FlexRequestIsp {
        span: span(70, 1),
        disposition: None,
        min_power: 0,
        max_power: 0,
    });
    r
}

/// The encoding of `r` with ISP 70 addressed twice; `encode` would refuse to write it.
fn with_conflict(r: &FlexRequest) -> String {
    Message::from(r.clone()).encode().unwrap().replacen(
        r#"<ISP Disposition="Available""#,
        r#"<ISP Start="70" MinPower="0" MaxPower="0"/><ISP Disposition="Available""#,
        1,
    )
}

fn agr_options() -> OpenOptions {
    OpenOptions::for_recipient(AGR.parse().unwrap())
}

// --- bounce addressing ---------------------------------------------------

#[test]
fn isp_conflict_is_answered_with_a_rejected_response() {
    // complete-protocol/SR-001
    let inner = flex_request().header.meta;
    assert!(Message::from(conflicting_request()).validate().is_err());
    let doc = seal_raw(&with_conflict(&flex_request()), DSO, "DSO");
    let e = open(doc.as_bytes(), &agr_options(), lookup).unwrap_err();
    assert_eq!(e.http_status(), 200);
    assert_eq!(e.disposition(), Disposition::Respond);
    assert_eq!(e.reason(), Some(&RejectionReason::IspConflict));
    let Some(Message::FlexRequestResponse(r)) = e.response(id(50), now()) else {
        panic!("expected a FlexRequestResponse");
    };
    assert_eq!(r.header().result(), AcceptedRejected::Rejected);
    let reason = r.header().rejection_reason().unwrap();
    assert!(reason.starts_with("ISP conflict: "), "{reason}");
    assert!(!reason.contains('['), "SR-011: no rule reference: {reason}");
    assert_eq!(r.flex_request_message_id(), inner.message_id);
    assert_eq!(r.header().meta().conversation_id, inner.conversation_id);
    assert_eq!(r.header().meta().recipient_domain.as_str(), DSO);
    assert_eq!(r.header().meta().sender_domain.as_str(), AGR);
    // The response is itself a valid message.
    xsd_valid(&Message::FlexRequestResponse(r).encode().unwrap());
}

#[test]
fn sender_mismatch_answers_the_verified_sender_only() {
    // complete-protocol/SR-001
    let mut req = flex_request();
    req.header.meta.sender_domain = "other.example".parse().unwrap();
    let doc = seal_raw(&Message::from(req).encode().unwrap(), DSO, "DSO");
    let e = open(doc.as_bytes(), &agr_options(), lookup).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::InvalidMessage));
    let resp = e.response(id(50), now()).unwrap();
    assert_eq!(resp.meta().recipient_domain.as_str(), DSO);
    assert!(resp.meta().recipient_domain.as_str() != "other.example");
}

#[test]
fn unknown_recipient_is_answered_from_a_served_domain() {
    // complete-protocol/SR-001
    let mut req = flex_request();
    req.header.meta.recipient_domain = "third.example".parse().unwrap();
    let doc = seal(&req.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    let e = open(doc.as_bytes(), &agr_options(), lookup).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::UnknownRecipient));
    let resp = e.response(id(50), now()).unwrap();
    assert_eq!(resp.meta().sender_domain.as_str(), AGR);
    assert_eq!(resp.meta().recipient_domain.as_str(), DSO);
}

#[test]
fn a_shared_endpoint_answers_from_the_addressed_domain() {
    // complete-protocol/SR-001: Figure 4-5, one endpoint for several domains.
    let opts = agr_options().also_for("agr2.example".parse().unwrap());
    let mut req = flex_request();
    req.header.meta.recipient_domain = "agr2.example".parse().unwrap();
    let doc = seal(&req.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    let opened = open(doc.as_bytes(), &opts, lookup).unwrap();
    let r = opened.reply(Reply::accepted(id(50), now())).unwrap();
    assert_eq!(r.meta().sender_domain.as_str(), "agr2.example");
}

fn domain() -> impl Strategy<Value = String> {
    "[a-z]{1,8}\\.example"
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn bounce_recipient_is_always_the_wrapper_sender(inner_sender in domain(), inner_recipient in domain(), conflict in any::<bool>()) {
        // complete-protocol/SR-001 (property)
        let mut req = flex_request();
        req.header.meta.sender_domain = inner_sender.parse().unwrap();
        req.header.meta.recipient_domain = inner_recipient.parse().unwrap();
        let xml = if conflict { with_conflict(&req) } else { Message::from(req).encode().unwrap() };
        let doc = seal_raw(&xml, DSO, "DSO");
        match open(doc.as_bytes(), &agr_options(), lookup) {
            Ok(opened) => {
                let r = opened.reply(Reply::accepted(id(9), now())).unwrap();
                prop_assert_eq!(r.meta().recipient_domain.as_str(), DSO);
            }
            Err(e) => {
                let r = e.response(id(9), now()).unwrap();
                prop_assert_eq!(r.meta().recipient_domain.as_str(), DSO);
                prop_assert_eq!(r.meta().sender_domain.as_str(), AGR);
            }
        }
    }
}

// --- SR-002: no response before trust ----------------------------------------------------

#[test]
fn transport_errors_produce_no_response() {
    // complete-protocol/SR-002
    let good = seal(&flex_request().into(), Role::Dso, &dso_key()).unwrap();
    let mut tampered = good.clone();
    let last = tampered.body.len() - 3;
    tampered.body[last] ^= 1;
    let e = open(tampered.to_xml().as_bytes(), &agr_options(), lookup).unwrap_err();
    assert_eq!((e.http_status(), e.response(id(9), now())), (401, None));
    assert_eq!(e.disposition(), Disposition::Transport(401));
    assert!(e.opened().is_none());

    let e = open(
        good.to_xml().as_bytes(),
        &agr_options(),
        |_: &InternetDomain, _| Err::<PublicKeys, _>(KeyLookupError("SERVFAIL".into())),
    )
    .unwrap_err();
    assert_eq!((e.http_status(), e.response(id(9), now())), (419, None));
    assert!(e.kind().is_temporary());
}

#[test]
fn a_schema_error_wins_over_an_earlier_rule_violation() {
    // complete-protocol/SR-002: a rule is only judged on a schema-valid message (R2).
    let broken =
        with_conflict(&flex_request()).replacen(r#" Revision="1""#, r#" Revision="one""#, 1);
    let e = open(
        seal_raw(&broken, DSO, "DSO").as_bytes(),
        &agr_options(),
        lookup,
    )
    .unwrap_err();
    assert_eq!(e.http_status(), 400, "{e}");
    assert!(e.response(id(9), now()).is_none());
}

// --- SR-003: never answer responses or TestMessages --------------------------------------

#[test]
fn responses_are_never_answered() {
    // complete-protocol/SR-003
    let resp = flex_order().reply(Reply::accepted(id(6), now()));
    let xml = Message::from(resp).encode().unwrap().replacen(
        r#"SenderDomain="agr.example""#,
        r#"SenderDomain="other.example""#,
        1,
    );
    let opts = OpenOptions::for_recipient(DSO.parse().unwrap());
    let e = open(seal_raw(&xml, AGR, "AGR").as_bytes(), &opts, lookup).unwrap_err();
    assert_eq!(e.http_status(), 200);
    assert!(e.response(id(9), now()).is_none());
    assert!(e.opened().is_some(), "the evidence is still there");
}

#[test]
fn test_messages_are_never_rejected_with_a_response() {
    // complete-protocol/SR-003
    let mut t = test_message();
    t.meta.recipient_domain = "third.example".parse().unwrap();
    let doc = seal(&t.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    let e = open(doc.as_bytes(), &agr_options(), lookup).unwrap_err();
    assert_eq!(e.http_status(), 200);
    assert!(e.response(id(9), now()).is_none());
}

// --- SR-012: evidence of what was rejected -----------------------------------------------

#[test]
fn a_rejection_keeps_the_verified_sealed_bytes() {
    // complete-protocol/SR-012
    let mut req = flex_request();
    req.header.meta.recipient_domain = "third.example".parse().unwrap();
    let signed = seal(&req.into(), Role::Dso, &dso_key()).unwrap();
    let e = open(signed.to_xml().as_bytes(), &agr_options(), lookup).unwrap_err();
    let opened = e.opened().expect("verified before it was rejected");
    assert_eq!(opened.sealed(), signed.body.as_slice());
    assert_eq!(opened.sender_domain().as_str(), DSO);
    assert_eq!(opened.sender_role(), Role::Dso);
}

// --- SR-004 / SR-005: replay guard -------------------------------------------------------

fn opened_order(n: u8) -> Opened {
    let mut o = flex_order();
    o.header.meta.message_id = id(n);
    let doc = seal(&o.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    open(doc.as_bytes(), &agr_options(), lookup).unwrap()
}

#[test]
fn replay_guard_classifies_duplicates() {
    // complete-protocol/SR-004
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(5));
    let first = opened_order(5);
    guard.check(&first, now()).unwrap();

    let e = guard.check(&first, now()).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::AlreadySubmitted));
    assert!(e.response(id(60), now()).is_some());

    let mut other = flex_order();
    other.order_reference = "ORD-OTHER".into();
    let doc = seal(&other.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    let second = open(doc.as_bytes(), &agr_options(), lookup).unwrap();
    assert_eq!(second.message_id(), first.message_id());
    let e = guard.check(&second, now()).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::DuplicateIdentifier));
}

#[test]
fn replay_guard_refuses_stale_messages_without_remembering_them() {
    // complete-protocol/SR-004
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(5));
    let o = opened_order(5);
    let later = now().checked_add(SignedDuration::from_mins(10)).unwrap();
    let e = guard.check(&o, later).unwrap_err();
    assert_eq!(e.http_status(), 200);
    assert!(
        e.rejection_reason()
            .starts_with("TimeStamp outside the accepted window")
    );
    assert!(guard.is_empty());
    guard.check(&o, now()).unwrap();
}

#[test]
fn replay_guard_forgets_after_the_window() {
    // complete-protocol/SR-004: an entry leaves only when a replay of it would be stale.
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(5));
    guard.check(&opened_order(5), now()).unwrap();
    let later = now().checked_add(SignedDuration::from_mins(6)).unwrap();
    assert!(guard.check(&opened_order(5), later).is_err(), "stale");
    // A fresh message at `later` evicts the old entry.
    let mut fresh = flex_order();
    fresh.header.meta.message_id = id(77);
    fresh.header.meta.timestamp = later;
    let doc = seal(&fresh.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    guard
        .check(
            &open(doc.as_bytes(), &agr_options(), lookup).unwrap(),
            later,
        )
        .unwrap();
    assert_eq!(guard.len(), 1);
}

#[test]
fn replay_guard_quota_is_per_sender() {
    // complete-protocol/SR-005
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(5)).with_capacity(3);
    for n in 1..=3 {
        guard.check(&opened_order(n), now()).unwrap();
    }
    let e = guard.check(&opened_order(4), now()).unwrap_err();
    assert_eq!(e.http_status(), 429);
    assert!(e.kind().is_temporary());
    assert!(e.response(id(9), now()).is_none());

    // Another sender is unaffected, and the first sender's entries are still there.
    let offer = flex_offer();
    let doc = seal(&offer.into(), Role::Agr, &agr_key()).unwrap().to_xml();
    let from_agr = open(
        doc.as_bytes(),
        &OpenOptions::for_recipient(DSO.parse().unwrap()),
        lookup,
    )
    .unwrap();
    guard.check(&from_agr, now()).unwrap();
    assert_eq!(
        guard.check(&opened_order(1), now()).unwrap_err().reason(),
        Some(&RejectionReason::AlreadySubmitted)
    );
}

// --- §3.5 vocabulary ---------------------------------------------------------------------

#[test]
fn rejection_reason_texts_are_the_specifications() {
    use RejectionReason as R;
    let all = [
        (R::InvalidSender, "Invalid Sender"),
        (R::InvalidMessage, "Invalid Message"),
        (R::UnknownRecipient, "Unknown Recipient"),
        (R::BarredSender, "Barred Sender"),
        (R::DuplicateIdentifier, "Duplicate Identifier"),
        (R::AlreadySubmitted, "Already Submitted"),
        (R::IspDurationRejected, "ISP duration rejected"),
        (R::TimeZoneRejected, "Time zone rejected"),
        (R::InvalidCongestionPoint, "Invalid congestion point"),
        (
            R::UnknownReference("FlexOfferMessageID"),
            "Unknown reference FlexOfferMessageID",
        ),
        (R::ReferencePeriodMismatch, "Reference Period mismatch"),
        (R::ReferenceMessageExpired, "Reference message expired"),
        (R::ReferenceMessageRevoked, "Reference message revoked"),
        (R::IspsOutOfBounds, "ISPs out of bounds"),
        (R::IspConflict, "ISP conflict"),
        (R::PeriodOutOfBounds, "Period out of bounds"),
        (R::ExpirationOutOfBounds, "ExpirationDateTime out of bounds"),
        (R::Other("Unauthorized".into()), "Unauthorized"),
    ];
    for (r, text) in &all {
        assert_eq!(r.to_string(), *text);
    }
    assert_eq!(
        R::join(&[R::IspConflict, R::PeriodOutOfBounds]),
        "ISP conflict; Period out of bounds"
    );
}

#[test]
fn applications_reject_with_their_own_reasons() {
    let opened = opened_order(5);
    let e = opened.reject(Rejection::because(
        RejectionReason::ReferenceMessageRevoked,
        "Offer 03030303-… was revoked at 12:01.",
    ));
    let Some(Message::FlexOrderResponse(r)) = e.response(id(61), now()) else {
        panic!()
    };
    assert_eq!(
        r.header().rejection_reason(),
        Some("Reference message revoked: Offer 03030303-… was revoked at 12:01.")
    );
}

#[test]
fn generic_replies_exist_for_every_request() {
    for (m, _) in all_messages() {
        let accepted = m.reply(Reply::accepted(id(70), now()));
        let rejected = m.reply(Reply::rejected(id(70), now(), "no"));
        if m.is_response() {
            assert!(
                accepted.is_none() && rejected.is_none(),
                "{}",
                m.type_name()
            );
            continue;
        }
        if m.type_name() == "AGRPortfolioQuery" {
            // An accepted answer must carry the CRO's views (003, found by fuzzing).
            assert!(accepted.is_none());
            let r = rejected.unwrap();
            assert!(r.is_response());
            assert_eq!(r.in_reply_to(), Some(m.meta().message_id));
            continue;
        }
        let a = accepted.unwrap_or_else(|| panic!("{}", m.type_name()));
        assert!(a.is_response());
        assert_eq!(a.meta().conversation_id, m.meta().conversation_id);
        if m.type_name() == "TestMessage" {
            assert!(rejected.is_none(), "SS-03");
            continue;
        }
        let r = rejected.unwrap();
        assert_eq!(
            r.in_reply_to(),
            Some(m.meta().message_id),
            "{}",
            r.type_name()
        );
        // Every generic rejection encodes, and all but SS-18 validate by the XSD.
        let xml = r.encode().unwrap();
        if r.type_name() != "AGRPortfolioQueryResponse" {
            xsd_valid(&xml);
        }
    }
}

fn order_stamped(n: u8, at: uftp::jiff::Timestamp) -> Opened {
    let mut o = flex_order();
    o.header.meta.message_id = id(n);
    o.header.meta.timestamp = at;
    let doc = seal(&o.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    open(doc.as_bytes(), &agr_options(), lookup).unwrap()
}

#[test]
fn replay_guard_forgets_in_timestamp_order_not_arrival_order() {
    // edges-and-ergonomics/SR-006
    let at = |m: i64| now().checked_add(SignedDuration::from_mins(m)).unwrap();
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(15));
    let newer = order_stamped(81, at(10));
    guard.check(&newer, at(10)).unwrap();
    guard.check(&order_stamped(82, at(0)), at(10)).unwrap(); // delayed, arrives second
    assert_eq!(guard.len(), 2);

    guard.check(&order_stamped(83, at(16)), at(16)).unwrap();
    assert_eq!(
        guard.len(),
        2,
        "the 12:00 entry left; 12:10 and 12:16 remain"
    );
    let e = guard.check(&newer, at(16)).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::AlreadySubmitted));
}

// the builders of OpenOptions take effect.
#[test]
fn open_options_builders_take_effect() {
    let doc = seal(&flex_request().into(), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    let third = OpenOptions::for_recipient("third.example".parse().unwrap());
    let e = open(doc.as_bytes(), &third, lookup).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::UnknownRecipient));
    open(
        doc.as_bytes(),
        &third.also_for(AGR.parse().unwrap()),
        lookup,
    )
    .unwrap();

    let tiny = agr_options().with_limits(Limits::default().with_max_bytes(64));
    assert_eq!(
        open(doc.as_bytes(), &tiny, lookup).unwrap_err().kind(),
        RejectKind::Limits
    );

    let full = Message::from(flex_settlement()).encode().unwrap();
    let (start, end) = (
        full.find("<ContractSettlement").unwrap(),
        full.rfind("</ContractSettlement>").unwrap() + "</ContractSettlement>".len(),
    );
    let inner = format!("{}{}", &full[..start], &full[end..]);
    let raw = seal_raw(&inner, DSO, "DSO");
    let strict = OpenOptions::default();
    assert!(open(raw.as_bytes(), &strict, lookup).is_err());
    let relaxed = strict.with_decode(DecodeOptions::default().allow_empty_contract_settlement());
    open(raw.as_bytes(), &relaxed, lookup).unwrap();
}

#[test]
fn only_key_lookup_and_rate_limits_are_temporary() {
    for kind in [
        RejectKind::Schema,
        RejectKind::Limits,
        RejectKind::Signature,
        RejectKind::LengthRequired,
        RejectKind::Header,
        RejectKind::Rule,
    ] {
        assert!(!kind.is_temporary(), "{kind:?}");
    }
    assert!(RejectKind::KeyLookup.is_temporary());
    assert!(RejectKind::RateLimited.is_temporary());
}

#[test]
fn a_guard_with_an_entry_is_not_empty() {
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(5));
    assert!(guard.is_empty());
    guard.check(&opened_order(5), now()).unwrap();
    assert!(!guard.is_empty());
}

#[test]
fn a_reason_converts_to_its_text() {
    assert_eq!(String::from(RejectionReason::IspConflict), "ISP conflict");
}

#[test]
fn a_full_quota_says_when_to_retry() {
    // readable-refusals: the oldest entry (12:00) leaves a 15-minute window at 12:15.
    let at = |m: i64| now().checked_add(SignedDuration::from_mins(m)).unwrap();
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(15)).with_capacity(2);
    guard.check(&order_stamped(91, at(0)), at(0)).unwrap();
    guard.check(&order_stamped(92, at(5)), at(5)).unwrap();
    let e = guard.check(&order_stamped(93, at(6)), at(6)).unwrap_err();
    assert_eq!(e.kind(), RejectKind::RateLimited);
    assert_eq!(e.retry_after(), Some(SignedDuration::from_mins(9)));
    // Other refusals carry no delay.
    let replay = guard.check(&order_stamped(92, at(5)), at(6)).unwrap_err();
    assert_eq!(replay.retry_after(), None);
}

#[test]
fn also_for_adds_to_the_served_domains() {
    let doc = seal(&flex_request().into(), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    let both = OpenOptions::for_recipient("third.example".parse().unwrap())
        .also_for("fourth.example".parse().unwrap());
    assert_eq!(both.recipients.len(), 2);
    let e = open(doc.as_bytes(), &both, lookup).unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::UnknownRecipient));
}

#[test]
fn an_unsolicited_false_offer_must_name_its_request() {
    let mut o = flex_request().offer(id(3), now(), now(), Currency::EUR, vec![]);
    o.flex_request_message_id = None;
    o.unsolicited = Some(false);
    let e = Message::from(o.clone()).validate().unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
    o.unsolicited = None;
    assert_ne!(
        Message::from(o)
            .validate()
            .err()
            .and_then(|e| e.reason().cloned()),
        Some(RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
}

#[test]
fn a_one_day_settlement_is_valid() {
    let mut s = flex_settlement();
    s.period_end = s.period_start;
    Message::from(s).validate().unwrap();
}
