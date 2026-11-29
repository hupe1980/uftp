//! `Outbox`: a response must answer a request this endpoint sent .
#![cfg(feature = "cs1")]

mod common;

use common::*;
use uftp::jiff::SignedDuration;
use uftp::*;

fn opened(m: impl Into<Message>, role: Role) -> Opened {
    let doc = seal(&m.into(), role, &key_for(role)).unwrap().to_xml();
    open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap()
}

fn outbox() -> Outbox {
    Outbox::new(SignedDuration::from_hours(1))
}

fn answer() -> Opened {
    opened(
        flex_request().reply(Reply::accepted(id(2), now())),
        Role::Agr,
    )
}

#[test]
fn a_response_to_a_recorded_request_passes() {
    let mut out = outbox();
    out.record(&flex_request().into(), now());
    let response = answer();
    out.check(&response, now()).unwrap();
    assert_eq!(
        out.request_for(response.message()),
        Some(&Message::from(flex_request()))
    );
}

#[test]
fn a_response_to_an_unknown_request_is_refused_without_an_answer() {
    // outbox/SR-001
    let e = outbox().check(&answer(), now()).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
    assert!(
        e.response(id(9), now()).is_none(),
        "responses get no responses"
    );
    assert!(
        e.to_string()
            .contains("names no FlexRequest this endpoint sent to agr.example"),
        "{e}"
    );
    let mut out = outbox();
    assert!(out.is_empty());
    out.record(&flex_request().into(), now());
    out.record(&flex_offer().into(), now());
    assert_eq!((out.len(), out.is_empty()), (2, false));
}

#[test]
fn a_third_party_cannot_answer() {
    // outbox/SR-001: the request went to other.example; agr.example answers it.
    let mut other = flex_request();
    other.header.meta.recipient_domain = "other.example".parse().unwrap();
    let mut out = outbox();
    out.record(&other.into(), now());
    let e = out.check(&answer(), now()).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
}

#[test]
fn a_response_of_the_wrong_type_is_refused() {
    // outbox/SR-001: a FlexRequestResponse naming a recorded FlexOffer's id.
    let mut out = outbox();
    let mut offer = flex_offer();
    offer.header.meta.message_id = id(1); // the id the FlexRequestResponse names
    offer.header.meta.sender_domain = DSO.parse().unwrap();
    offer.header.meta.recipient_domain = AGR.parse().unwrap();
    out.record(&offer.into(), now());
    let e = out.check(&answer(), now()).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
}

#[test]
fn a_response_to_another_served_domain_is_refused() {
    // outbox/SR-001: the request went out from agr-a; the answer is addressed to agr-b.
    let mut out = outbox();
    let mut request = flex_request();
    request.header.meta.sender_domain = "dso-a.example".parse().unwrap();
    out.record(&request.into(), now());
    let e = out.check(&answer(), now()).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
}

#[test]
fn requests_pass_and_responses_are_not_recorded() {
    let mut out = outbox();
    out.check(&opened(flex_request(), Role::Dso), now())
        .unwrap();
    out.record(answer().message(), now());
    assert!(out.is_empty(), "a response is not a request");
}

#[test]
fn an_entry_leaves_after_the_retention() {
    // outbox/SR-002
    let mut out = outbox();
    out.record(&flex_request().into(), now());
    assert_eq!(out.len(), 1);
    let at = |s: i64| now().checked_add(SignedDuration::from_secs(s)).unwrap();
    out.check(&answer(), at(3600)).unwrap();
    let e = out.check(&answer(), at(3601)).unwrap_err();
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
    assert!(out.is_empty());
}

#[test]
fn every_response_type_names_its_reference() {
    for (m, _) in all_messages() {
        let name = m.type_name();
        match (m.is_response(), m.reference_attribute()) {
            (false, None) => {}
            (true, Some(attr)) => assert!(attr.ends_with("MessageID"), "{name}: {attr}"),
            (true, None) => assert_eq!(name, "TestMessageResponse", "SS-03"),
            (false, Some(attr)) => panic!("{name} is a request but names {attr}"),
        }
    }
}

#[test]
fn an_endpoint_with_an_outbox_checks_responses() {
    // The same through Endpoint, and an Endpoint without an outbox.
    let options = OpenOptions::for_recipient(DSO.parse().unwrap());
    let doc = seal(
        &flex_request().reply(Reply::accepted(id(2), now())).into(),
        Role::Agr,
        &agr_key(),
    )
    .unwrap()
    .to_xml();
    let mut plain = Endpoint::new(options.clone(), SignedDuration::from_mins(15));
    plain.receive(doc.as_bytes(), now(), lookup).unwrap();
    assert!(plain.outbox().is_none());

    let mut e = Endpoint::new(options, SignedDuration::from_mins(15)).with_outbox(outbox());
    let refused = e.receive(doc.as_bytes(), now(), lookup).unwrap_err();
    assert_eq!(
        refused.reason(),
        Some(&RejectionReason::UnknownReference("FlexRequestMessageID"))
    );
    e.sent(&flex_request().into(), now());
    let received = e.receive(doc.as_bytes(), now(), lookup).unwrap();
    assert_eq!(
        e.outbox().unwrap().request_for(received.message()),
        Some(&Message::from(flex_request()))
    );
}
