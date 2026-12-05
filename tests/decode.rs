//! `Message::decode_unverified`: XML the caller already trusts, read with the limits,
//! schema and rules `open` applies to a payload. Runs in every feature set.

mod common;

use common::*;
use uftp::*;

/// A FlexRequest whose first, Requested ISP spans zero (MinPower -10000, MaxPower 10000):
/// schema-valid, but against *Requested Power discrepancy* (§3.8.2).
fn rule_breaking_request() -> String {
    let xml = Message::from(flex_request()).encode().unwrap();
    let broken = xml.replacen(
        r#"MinPower="-500000" MaxPower="0""#,
        r#"MinPower="-10000" MaxPower="10000""#,
        1,
    );
    assert_ne!(broken, xml, "the fixture's attributes changed");
    broken
}

fn read(xml: &str) -> Result<Message, Rejection> {
    Message::decode_unverified(xml, DecodeOptions::default())
}

#[test]
fn every_type_reads_back_equal() {
    // decode-unverified/SR-005
    for (message, _) in all_messages() {
        let xml = message.encode().unwrap();
        assert_eq!(read(&xml).unwrap(), message, "{}", message.type_name());
        let bytes = xml.into_bytes();
        assert_eq!(
            Message::decode_unverified(&bytes, DecodeOptions::default()).unwrap(),
            message
        );
    }
}

#[test]
fn a_broken_rule_is_refused_and_has_no_response() {
    // decode-unverified/SR-005
    let e = read(&rule_breaking_request()).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Rule, "{e}");
    assert_eq!(
        e.reason(),
        Some(&RejectionReason::RequestedPowerDiscrepancy)
    );
    #[cfg(feature = "cs1")]
    assert!(e.response(id(9), now()).is_none());
}

#[test]
fn the_ss02_relaxation_applies() {
    let full = Message::from(flex_settlement()).encode().unwrap();
    let (start, end) = (
        full.find("<ContractSettlement").unwrap(),
        full.rfind("</ContractSettlement>").unwrap() + "</ContractSettlement>".len(),
    );
    let inner = format!("{}{}", &full[..start], &full[end..]);
    assert_eq!(read(&inner).unwrap_err().kind(), RejectKind::Schema);
    let relaxed = DecodeOptions::default().allow_empty_contract_settlement();
    assert!(Message::decode_unverified(&inner, relaxed).is_ok());
}

#[test]
fn malformed_and_foreign_documents_are_schema_refusals() {
    for xml in [
        "",
        "   ",
        "<FlexRequest",
        "<html/>",
        "<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a \"b\">]><TestMessage/>",
    ] {
        assert_eq!(read(xml).unwrap_err().kind(), RejectKind::Schema, "{xml:?}");
    }
}

#[test]
fn an_xml_declaration_is_read() {
    let xml = Message::from(test_message()).encode().unwrap();
    assert!(xml.starts_with("<?xml"), "{xml}");
    read(&xml).unwrap();
    let bare = &xml[xml.find("?>").unwrap() + 2..];
    read(bare).unwrap();
}

#[test]
fn limits_apply() {
    // decode-unverified/SR-004
    let xml = Message::from(flex_settlement()).encode().unwrap();
    let at = |limits: Limits| {
        Message::decode_unverified(&xml, DecodeOptions::default().with_limits(limits))
    };
    at(Limits::default().with_max_bytes(xml.len())).unwrap();
    for limits in [
        Limits::default().with_max_bytes(xml.len() - 1),
        Limits::default().with_max_depth(2),
        Limits::default().with_max_elements(3),
    ] {
        assert_eq!(
            at(limits).unwrap_err().kind(),
            RejectKind::Limits,
            "{limits:?}"
        );
    }
}

#[cfg(feature = "cs1")]
#[test]
fn an_envelope_is_refused_with_a_hint() {
    // decode-unverified/SR-003
    let doc = seal(&Message::from(flex_request()), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    let e = read(&doc).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Schema);
    assert!(e.to_string().contains("uftp::open"), "{e}");
}

#[cfg(feature = "cs1")]
#[test]
fn refusals_match_those_of_open() {
    // decode-unverified/SR-004, decode-unverified/SR-005
    let deep = format!("{}<TestMessage/>{}", "<a>".repeat(40), "</a>".repeat(40));
    for inner in [rule_breaking_request(), "<html/>".to_string(), deep] {
        let opened = open(
            seal_raw(&inner, DSO, "DSO").as_bytes(),
            &OpenOptions::default(),
            lookup,
        )
        .unwrap_err();
        assert_eq!(read(&inner).unwrap_err().kind(), opened.kind(), "{inner}");
    }
}

#[cfg(feature = "cs1")]
#[test]
fn a_byte_order_mark_is_read_as_open_reads_it_accepted() {
    let xml = format!(
        "\u{feff}{}",
        Message::from(test_message()).encode().unwrap()
    );
    let through_open = open(
        seal_raw(&xml, DSO, "DSO").as_bytes(),
        &OpenOptions::default(),
        lookup,
    )
    .map(Opened::into_message)
    .map_err(|e| e.kind());
    assert!(through_open.is_ok(), "{through_open:?}");
    assert_eq!(read(&xml).map_err(|e| e.kind()), through_open);
}
