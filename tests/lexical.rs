//! The lexical forms of times and durations: uftp and xmllint, an independent XSD
//! implementation, judge each one.

mod common;

use common::*;
use uftp::*;

/// A FlexRequest with the value of `attribute` replaced; the fixture's expiry and first ISPs
/// stay valid for each duration tried.
fn with(attribute: &str, value: &str) -> String {
    let xml = Message::from(test_message()).encode().unwrap();
    let xml = if attribute == "ISP-Duration" {
        let mut r = flex_request();
        r.isps = vec![FlexRequestIsp::requested(span(1, 1), -1, 0)];
        r.expiration = now();
        Message::from(r).encode().unwrap()
    } else {
        xml
    };
    let start = xml.find(&format!("{attribute}=\"")).unwrap() + attribute.len() + 2;
    let end = start + xml[start..].find('"').unwrap();
    format!("{}{value}{}", &xml[..start], &xml[end..])
}

fn read(attribute: &str, value: &str) -> Result<Message, Rejection> {
    Message::decode_unverified(with(attribute, value), DecodeOptions::default())
}

/// uftp accepts `value` exactly if xmllint does.
fn agree(attribute: &str, value: &str, accepted: bool) {
    let ours = read(attribute, value);
    assert_eq!(ours.is_ok(), accepted, "{attribute}={value}: {ours:?}");
    if let Err(e) = ours {
        assert_eq!(e.kind(), RejectKind::Schema, "{value}");
    }
    if let Some(theirs) = xmllint(&with(attribute, value)) {
        assert_eq!(theirs, accepted, "xmllint on {attribute}={value}");
    }
}

#[test]
fn time_stamps_follow_xs_date_time() {
    for (value, instant) in [
        ("2026-12-01T10:00:00Z", "2026-12-01T10:00:00Z"),
        ("2026-12-01T10:00:00+01:00", "2026-12-01T09:00:00Z"),
        ("2026-12-01T10:00:00-09:30", "2026-12-01T19:30:00Z"),
        ("2026-12-01T10:00:00.5Z", "2026-12-01T10:00:00.5Z"),
        (
            "2026-12-01T10:00:00.1234567891Z",
            "2026-12-01T10:00:00.123456789Z",
        ),
        ("2026-12-31T24:00:00Z", "2027-01-01T00:00:00Z"),
        ("2026-12-31T24:00:00.000Z", "2027-01-01T00:00:00Z"),
        ("2026-12-01T10:00:00+14:00", "2026-11-30T20:00:00Z"),
    ] {
        agree("TimeStamp", value, true);
        assert_eq!(
            read("TimeStamp", value).unwrap().meta().timestamp,
            instant.parse().unwrap(),
            "{value}"
        );
    }
    for value in [
        "",
        "2026-12-01 10:00:00Z",
        "2026-12-01t10:00:00Z",
        "2026-12-01T10:00:00z",
        "2026-12-01T10:00:00Z[UTC]",
        "20261201T100000Z",
        "2026-12-01T10Z",
        "2026-12-01T10:00Z",
        "2026-12-01T10:00:00,5Z",
        "2026-12-01T10:00:00.Z",
        "2026-12-01T10:00:00+01",
        "2026-12-01T10:00:00+0100",
        "2026-12-01T10:00:00+14:01",
        "2026-12-01T10:00:00+01:60",
        "2026-12-01T10:00:60Z",
        "2026-12-01T24:00:01Z",
        "2026-12-01T24:00:00.1Z",
        "2026-12-01T25:00:00Z",
        "2026-02-30T10:00:00Z",
        "0000-01-01T00:00:00Z",
        "2026-12-01T10:00:00é",
    ] {
        agree("TimeStamp", value, false);
    }
    // The XSD allows a time without an offset; the specification does not (§4.2.2).
    assert!(read("TimeStamp", "2026-12-01T10:00:00").is_err());
}

#[test]
fn isp_durations_follow_xs_duration() {
    for (value, minutes) in [
        ("PT15M", 15),
        ("PT0H15M", 15),
        ("P0DT15M", 15),
        ("PT900S", 15),
        ("PT14M60S", 15),
        ("PT1H", 60),
        ("PT60M", 60),
        ("P1D", 1440),
    ] {
        agree("ISP-Duration", value, true);
        assert_eq!(
            value.parse::<IspDuration>().unwrap().minutes(),
            minutes,
            "{value}"
        );
    }
    for value in [
        "", "P", "PT", "15M", "PT15", "P1DT", "pt15m", "PT15M1H", "PT1.5M",
    ] {
        agree("ISP-Duration", value, false);
    }
    // Valid durations, but no ISP length.
    for value in [
        "PT0M",
        "PT7M",
        "PT15M30S",
        "P1M",
        "P1Y",
        "-PT15M",
        "PT99999999999999999999H",
    ] {
        assert!(value.parse::<IspDuration>().is_err(), "{value}");
    }
}

#[test]
fn periods_are_days() {
    let with_period = |value: &str| {
        let xml = Message::from(agr_portfolio_query()).encode().unwrap();
        let start = xml.find(" Period=\"").unwrap() + 9;
        format!("{}{value}{}", &xml[..start], &xml[start + 10..])
    };
    for (value, accepted) in [
        ("2028-02-29", true),
        ("2026-02-29", false),
        ("0000-01-01", false),
        ("2026-W49-2", false),
        ("20261201", false),
    ] {
        let xml = with_period(value);
        let ours = Message::decode_unverified(&xml, DecodeOptions::default());
        assert_eq!(ours.is_ok(), accepted, "{value}: {ours:?}");
        if let Some(theirs) = xmllint(&xml) {
            assert_eq!(theirs, accepted, "xmllint on {value}");
        }
    }
}
