//! One test per acceptance scenario of the security requirements in
//! the wire-core feature (markers `wire-core/SR-###`).
#![cfg(feature = "cs1")]

mod common;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::*;
use uftp::jiff::SignedDuration;
use uftp::*;

fn sealed_request() -> SignedMessage {
    seal(&flex_request().into(), Role::Dso, &dso_key()).unwrap()
}

fn open_doc(doc: &str) -> Result<Opened, Rejection> {
    open(doc.as_bytes(), &OpenOptions::default(), lookup)
}

/// A wrapper whose body is `inner` signed by `key`, bypassing `seal`'s own checks, so the
/// receiver's checks are tested on their own.
fn forge(inner: &str, domain: &str, role: &str, key: &SigningKey) -> String {
    let body = sign_raw(key, inner.as_bytes());
    format!(
        r#"<SignedMessage SenderDomain="{domain}" SenderRole="{role}" Body="{}"/>"#,
        STANDARD.encode(body)
    )
}

fn sign_raw(key: &SigningKey, msg: &[u8]) -> Vec<u8> {
    // Independent signer: ed25519 over the raw bytes, laid out as crypto_sign does.
    use ed25519_dalek::Signer as _;
    let seed = if key.verifying_key() == dso_key().verifying_key() {
        [1u8; 32]
    } else {
        [2u8; 32]
    };
    let k = ed25519_dalek::SigningKey::from_bytes(&seed);
    let mut out = k.sign(msg).to_bytes().to_vec();
    out.extend_from_slice(msg);
    out
}

// --- SR-001: verify before parse -------------------------------------------------------

#[test]
fn sr001_wrong_key_is_401_and_body_never_parsed() {
    // wire-core/SR-001, decode-unverified/SR-001
    // The body is not XML at all: if the decoder ran first, this would be a 400.
    let doc = forge("this is not XML <<<", DSO, "DSO", &agr_key());
    let e = open_doc(&doc).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Signature);
    assert_eq!(e.http_status(), 401);
}

#[test]
fn sr001_valid_request_opens() {
    // wire-core/SR-001
    let opened = open_doc(&sealed_request().to_xml()).unwrap();
    assert_eq!(opened.message(), &Message::FlexRequest(flex_request()));
}

#[test]
fn sr001_failed_lookup_is_419() {
    // wire-core/SR-001
    let doc = sealed_request().to_xml();
    let e = open(doc.as_bytes(), &OpenOptions::default(), |_, _| {
        Err::<PublicKeys, _>(KeyLookupError("DNS SERVFAIL".into()))
    })
    .unwrap_err();
    assert_eq!(e.kind(), RejectKind::KeyLookup);
    assert_eq!(e.http_status(), 419);
    assert!(e.kind().is_temporary());
}

#[test]
fn sr001_tampered_body_is_401() {
    // wire-core/SR-001
    let mut s = sealed_request();
    let last = s.body.len() - 3;
    s.body[last] ^= 0x01;
    assert_eq!(open_doc(&s.to_xml()).unwrap_err().http_status(), 401);
}

// --- SR-002: sender binding and roles ---------------------------------------------------

#[test]
fn sr002_inner_domain_must_match_wrapper() {
    // wire-core/SR-002
    let mut req = flex_request();
    req.header.meta.sender_domain = "other.example".parse().unwrap();
    let inner = Message::from(req).encode().unwrap();
    let doc = forge(&inner, DSO, "DSO", &dso_key());
    let e = open_doc(&doc).unwrap_err();
    // Superseded by complete-protocol/SR-001: valid UFTP XML from a verified sender is
    // answered with 200 and a Rejected response (UFTP App. 4 §4), "Invalid Message".
    assert_eq!(e.http_status(), 200);
    assert_eq!(e.reason(), Some(&RejectionReason::InvalidMessage));
    assert!(
        e.message().contains("dso.example") && e.message().contains("other.example"),
        "{e}"
    );
    let response = e.response(id(99), now()).expect("a request is answered");
    assert_eq!(
        response.meta().recipient_domain.as_str(),
        DSO,
        "the verified sender"
    );
}

#[test]
fn sr002_agr_may_not_send_flex_order() {
    // wire-core/SR-002
    let mut order = flex_order();
    order.header.meta.sender_domain = AGR.parse().unwrap();
    let inner = Message::from(order.clone()).encode().unwrap();
    let doc = forge(&inner, AGR, "AGR", &agr_key());
    let e = open_doc(&doc).unwrap_err();
    assert_eq!(e.http_status(), 200);
    assert_eq!(e.reason(), Some(&RejectionReason::InvalidMessage));
    assert!(
        e.message().contains("AGR") && e.message().contains("FlexOrder"),
        "{e}"
    );
    // seal refuses the same combination on the sending side.
    assert!(seal(&order.into(), Role::Agr, &agr_key()).is_err());
}

// --- SR-003: no DTD, no entities ---------------------------------------------------------

#[test]
fn sr003_recursive_entity_in_wrapper_refused() {
    // wire-core/SR-003
    let doc = r#"<?xml version="1.0"?><!DOCTYPE lolz [<!ENTITY lol "lol"><!ENTITY lol2 "&lol;&lol;&lol;">]><SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body="&lol2;"/>"#;
    let e = open_doc(doc).unwrap_err();
    assert_eq!(e.http_status(), 400);
    assert!(e.rule_ref().contains("no DOCTYPE"), "{e}");
}

#[test]
fn sr003_external_entity_in_signed_body_refused() {
    // wire-core/SR-003
    let inner = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><TestMessage Version="3.1.0" SenderDomain="dso.example" RecipientDomain="agr.example" TimeStamp="2026-11-30T12:00:00Z" MessageID="01010101-0101-0101-0101-010101010101" ConversationID="&xxe;"/>"#;
    let e = open_doc(&forge(inner, DSO, "DSO", &dso_key())).unwrap_err();
    assert_eq!(e.http_status(), 400);
    assert!(e.rule_ref().contains("no DOCTYPE"), "{e}");
}

#[test]
fn sr003_processing_instruction_refused() {
    // wire-core/SR-003
    let doc = r#"<?xml version="1.0"?><?evil cmd?><SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body=""/>"#;
    assert!(open_doc(doc).unwrap_err().rule_ref().contains("[XML]"));
}

// --- SR-004: limits ------------------------------------------------------------------

#[test]
fn sr004_oversized_document_refused_by_size() {
    // wire-core/SR-004
    let big = format!(
        r#"<SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body="{}"/>"#,
        "A".repeat(5 * 1024 * 1024)
    );
    let e = open_doc(&big).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Limits);
}

#[test]
fn sr004_deep_nesting_refused() {
    // wire-core/SR-004
    let deep = format!(
        "<SignedMessage>{}{}</SignedMessage>",
        "<x>".repeat(10_000),
        "</x>".repeat(10_000)
    );
    assert_eq!(open_doc(&deep).unwrap_err().kind(), RejectKind::Limits);
}

#[test]
fn sr004_caller_lowered_limit_applies() {
    // wire-core/SR-004
    // The decoded body is always smaller than its Base64 in the wrapper, so the wrapper's
    // byte limit bounds the body as well; the body is still checked against it.
    let doc = sealed_request().to_xml();
    let tight = OpenOptions::default().with_limits(Limits::default().with_max_bytes(doc.len()));
    assert!(open(doc.as_bytes(), &tight, lookup).is_ok());
    let tighter = OpenOptions::default().with_limits(Limits::default().with_max_bytes(200));
    assert_eq!(
        open(doc.as_bytes(), &tighter, lookup).unwrap_err().kind(),
        RejectKind::Limits
    );
}

#[test]
fn sr004_limits_cannot_be_disabled() {
    // wire-core/SR-004
    let l = Limits::default()
        .with_max_bytes(usize::MAX)
        .with_max_depth(0)
        .with_max_elements(usize::MAX);
    assert_eq!(l.max_bytes(), Limits::MAX_BYTES_CAP);
    assert_eq!(l.max_depth(), 1);
    assert_eq!(l.max_elements(), Limits::MAX_ELEMENTS_CAP);
}

// --- SR-005: strict signatures and keys -------------------------------------------------

#[test]
fn sr005_non_canonical_s_refused() {
    // wire-core/SR-005
    // Add the group order L to S: the same signature in a non-canonical encoding.
    const L: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let mut s = sealed_request();
    let mut carry = 0u16;
    for i in 0..32 {
        let v = u16::from(s.body[32 + i]) + u16::from(L[i]) + carry;
        s.body[32 + i] = (v & 0xff) as u8;
        carry = v >> 8;
    }
    assert_eq!(open_doc(&s.to_xml()).unwrap_err().http_status(), 401);
}

#[test]
fn sr005_small_order_key_refused() {
    // wire-core/SR-005
    // The identity point (y = 1) has small order.
    let mut bytes = [0u8; 64];
    bytes[0] = 1;
    let e = format!("cs1.{}", STANDARD.encode(bytes))
        .parse::<PublicKeys>()
        .unwrap_err();
    assert!(e.message().contains("small order"), "{e}");
}

#[test]
fn sr005_key_length_and_prefix() {
    // wire-core/SR-005
    assert!(
        format!("cs1.{}", STANDARD.encode([9u8; 63]))
            .parse::<PublicKeys>()
            .unwrap_err()
            .message()
            .contains("63")
    );
    assert!(
        format!("cs2.{}", STANDARD.encode([9u8; 64]))
            .parse::<PublicKeys>()
            .unwrap_err()
            .message()
            .contains("cs1.")
    );
}

// --- SR-006: replay inputs ----------------------------------------------------------------

#[test]
fn sr006_freshness_window() {
    // wire-core/SR-006
    let opened = open_doc(&sealed_request().to_xml()).unwrap();
    assert_eq!(opened.message_id(), id(1));
    assert_eq!(opened.conversation_id(), id(1));
    let later = now().checked_add(SignedDuration::from_mins(10)).unwrap();
    assert!(!opened.is_fresh(later, SignedDuration::from_mins(5)));
    assert!(opened.is_fresh(later, SignedDuration::from_mins(15)));
    let earlier = now().checked_sub(SignedDuration::from_mins(10)).unwrap();
    assert!(
        !opened.is_fresh(earlier, SignedDuration::from_mins(5)),
        "a timestamp from the future is not fresh either"
    );
}

// --- SR-007: key hygiene ----------------------------------------------------------------

#[test]
fn sr007_debug_reveals_nothing() {
    // wire-core/SR-007
    let seed = [0x5a; 32];
    let k = SigningKey::from_seed(&seed);
    let shown = format!("{k:?} {k:#?}");
    assert!(
        !shown.contains("5a") && !shown.contains("90") && !shown.contains(&STANDARD.encode(seed)),
        "{shown}"
    );
    assert!(shown.contains("redacted"));
}

// --- SR-008: evidence -----------------------------------------------------------------------

#[test]
fn sr008_sealed_bytes_returned_and_reverifiable() {
    // wire-core/SR-008
    let s = sealed_request();
    let opened = open_doc(&s.to_xml()).unwrap();
    assert_eq!(opened.sealed(), &s.body[..]);
    assert_eq!(opened.sender_domain().as_str(), DSO);
    assert_eq!(opened.sender_role(), Role::Dso);
    // Re-verify the evidence later, from the stored bytes alone.
    let again = SignedMessage {
        sender_domain: opened.sender_domain().clone(),
        sender_role: opened.sender_role(),
        body: opened.sealed().to_vec(),
    };
    assert_eq!(
        open_doc(&again.to_xml()).unwrap().message(),
        opened.message()
    );
}

// --- decode-unverified/SR-001: the receive path never reads unverified -------------------

#[test]
fn the_receive_path_never_calls_the_unverified_reader() {
    // decode-unverified/SR-001
    // `open`, `Endpoint` and `http` are the receive path; the wrong-key test above shows
    // that `open` refuses before parsing.
    for (file, source) in [
        ("envelope.rs", include_str!("../src/envelope.rs")),
        ("endpoint.rs", include_str!("../src/endpoint.rs")),
        ("http.rs", include_str!("../src/http.rs")),
        ("transport.rs", include_str!("../src/transport.rs")),
        ("outbox.rs", include_str!("../src/outbox.rs")),
        ("replay.rs", include_str!("../src/replay.rs")),
    ] {
        let code: String = source
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect();
        assert!(
            !code.contains("decode_unverified"),
            "src/{file} calls the unverified reader"
        );
    }
}
