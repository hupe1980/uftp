//! `Endpoint`: one receive pipeline, in the order the specification needs .
#![cfg(feature = "cs1")]

mod common;

use common::*;
use uftp::jiff::SignedDuration;
use uftp::*;

fn endpoint() -> Endpoint {
    // One endpoint for both sides, so offers (to the DSO) and requests (to the AGR) arrive.
    Endpoint::new(OpenOptions::for_recipient(AGR.parse().unwrap()).also_for(DSO.parse().unwrap()))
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
    // one case per stage.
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
    let again = again.unwrap_err();
    assert_eq!(again.reason(), Some(&RejectionReason::AlreadySubmitted));
    assert_eq!(again.disposition(), Disposition::Acknowledge);
}

#[test]
fn without_a_market_no_market_rule_applies() {
    let mut e = Endpoint::new(OpenOptions::default());
    e.receive(sealed(london(), Role::Dso).as_bytes(), now(), lookup)
        .unwrap();
}

#[test]
fn a_refused_message_does_not_block_its_correction() {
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
    let mut e = endpoint().with_replay_guard(ReplayGuard::new().with_capacity(1));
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

// --- Retries, copies and restarts (§3.5, App. 4 §2 and §3) ------------------------------

fn after(minutes: i64) -> uftp::jiff::Timestamp {
    now()
        .checked_add(SignedDuration::from_mins(minutes))
        .unwrap()
}

/// A copy counts as submitted: 200, nothing sent, and the message is there to look at.
fn assert_copy(r: Result<Opened, Rejection>) {
    let e = r.expect_err("a copy is not acted on again");
    assert_eq!(e.reason(), Some(&RejectionReason::AlreadySubmitted), "{e}");
    assert_eq!(e.http_status(), 200);
    assert!(e.response(id(90), now()).is_none(), "{e}");
    assert!(e.opened().is_some());
}

#[test]
fn a_first_delivery_may_come_a_day_late_but_not_later() {
    let doc = sealed(flex_order(), Role::Dso);
    endpoint()
        .receive(doc.as_bytes(), after(90), lookup)
        .unwrap();
    // A TestMessage has no Period that could end first.
    let doc = sealed(test_message(), Role::Dso);
    let mut e = Endpoint::new(OpenOptions::default());
    e.receive(doc.as_bytes(), after(24 * 60), lookup).unwrap();
    let old = Endpoint::new(OpenOptions::default())
        .receive(doc.as_bytes(), after(24 * 60 + 1), lookup)
        .unwrap_err();
    assert!(old.message().contains("before"), "{old}");
}

#[test]
fn a_message_from_the_future_is_refused_beyond_the_skew() {
    let doc = sealed(flex_request(), Role::Dso);
    endpoint()
        .receive(doc.as_bytes(), after(-5), lookup)
        .unwrap();
    let e = endpoint()
        .receive(doc.as_bytes(), after(-6), lookup)
        .unwrap_err();
    assert!(e.message().contains("the clocks differ"), "{e}");
}

#[test]
fn a_copy_stays_a_copy_after_the_offer_expired() {
    let mut e = endpoint();
    let doc = sealed(flex_offer(), Role::Agr); // expires at 16:00Z, four hours after now()
    e.receive(doc.as_bytes(), now(), lookup).unwrap();
    assert_copy(e.receive(doc.as_bytes(), after(1), lookup));
    assert_copy(e.receive(doc.as_bytes(), after(5 * 60), lookup));
}

#[test]
fn the_same_content_under_a_new_key_is_a_copy() {
    // Footnote 17: both keys are published during a rollover.
    let new_key = SigningKey::from_seed(&[9; 32]);
    let both = |_: &InternetDomain, _: Role| {
        Ok::<_, KeyLookupError>(vec![keys_of(&dso_key()), keys_of(&new_key)])
    };
    let mut e = endpoint();
    let old = sealed(flex_request(), Role::Dso);
    let new = seal(&flex_request().into(), Role::Dso, &new_key)
        .unwrap()
        .to_xml();
    assert_ne!(old, new);
    e.receive(old.as_bytes(), now(), both).unwrap();
    assert_copy(e.receive(new.as_bytes(), now(), both));
}

#[test]
fn a_message_that_was_not_stored_can_be_retried() {
    let mut e = endpoint();
    let doc = sealed(flex_request(), Role::Dso);
    let opened = e.receive(doc.as_bytes(), now(), lookup).unwrap();
    assert!(e.forget(&opened));
    assert!(!e.forget(&opened), "nothing left to forget");
    e.receive(doc.as_bytes(), after(1), lookup).unwrap();
}

#[test]
fn forgetting_a_duplicate_keeps_the_original() {
    let mut e = endpoint();
    let doc = sealed(flex_request(), Role::Dso);
    e.receive(doc.as_bytes(), now(), lookup).unwrap();
    let mut other = flex_request();
    other.revision = 2;
    let refused = e
        .receive(sealed(other, Role::Dso).as_bytes(), now(), lookup)
        .unwrap_err();
    assert_eq!(
        refused.reason(),
        Some(&RejectionReason::DuplicateIdentifier)
    );
    assert_eq!(refused.disposition(), Disposition::Respond);
    assert!(!e.forget(refused.opened().unwrap()));
    assert_copy(e.receive(doc.as_bytes(), now(), lookup));
}

#[test]
fn receipts_restore_the_memory_after_a_restart() {
    let mut before = endpoint();
    let doc = sealed(flex_request(), Role::Dso);
    let stored = before
        .receive(doc.as_bytes(), now(), lookup)
        .unwrap()
        .receipt();

    let mut e = endpoint().with_replay_guard(ReplayGuard::new().with_receipts([stored.clone()]));
    assert_copy(e.receive(doc.as_bytes(), after(60), lookup));
    let mut other = flex_request();
    other.revision = 2;
    assert_eq!(
        reason(e.receive(sealed(other, Role::Dso).as_bytes(), after(60), lookup)),
        Some(RejectionReason::DuplicateIdentifier)
    );

    // Twice the same receipt is one entry, and all receipts count towards the quota.
    let mut second = stored.clone();
    second.message_id = id(70);
    let guard = ReplayGuard::new()
        .with_capacity(1)
        .with_receipts([stored.clone(), stored, second]);
    assert_eq!(guard.len(), 2);
    let mut third = flex_request();
    third.header.meta.message_id = id(71);
    let full = endpoint()
        .with_replay_guard(guard)
        .receive(sealed(third, Role::Dso).as_bytes(), now(), lookup)
        .unwrap_err();
    assert_eq!(full.kind(), RejectKind::RateLimited);
}

#[test]
fn the_outbox_is_rebuilt_from_stored_messages() {
    let request = flex_request();
    let answer = sealed(request.reply(Reply::accepted(id(2), now())), Role::Agr);
    let restarted = || endpoint().with_outbox(Outbox::new(SignedDuration::from_hours(24)));
    assert_eq!(
        reason(restarted().receive(answer.as_bytes(), after(1), lookup)),
        Some(RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
    let mut e = restarted();
    e.sent(&request.into(), now());
    e.receive(answer.as_bytes(), after(1), lookup).unwrap();
}
