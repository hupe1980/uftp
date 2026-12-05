//! The simple types refuse what the XSD forbids, each at its boundary.

mod common;

#[cfg(feature = "cs1")]
use base64::Engine as _;
use common::*;
use uftp::*;

fn refuses<T: std::str::FromStr<Err = Rejection>>(bad: &[&str]) {
    for s in bad {
        assert!(s.parse::<T>().is_err(), "{s:?} should be refused");
    }
}

fn accepts<T: std::str::FromStr<Err = Rejection>>(good: &[&str]) {
    for s in good {
        if let Err(e) = s.parse::<T>() {
            panic!("{s:?} should be accepted: {e}");
        }
    }
}

#[test]
fn spec_version() {
    accepts::<SpecVersion>(&["3.1.0", "3.10.2"]);
    refuses::<SpecVersion>(&["3.1", "3..0", "3.a.0", "3.1.0.1", ""]);
}

#[test]
fn message_uuid() {
    accepts::<MessageUuid>(&["01010101-0101-0101-0101-010101010101"]);
    refuses::<MessageUuid>(&[
        "0101010-0101-0101-0101-0101010101010", // right characters, wrong group lengths
        "zzzzzzzz-0101-0101-0101-010101010101", // right lengths, not hex
        "01010101-0101-0101-0101",
    ]);
    for bad in [
        "0101010-0101-0101-0101-0101010101010",
        "zzzzzzzz-0101-0101-0101-010101010101",
    ] {
        let e = bad.parse::<MessageUuid>().unwrap_err();
        assert!(
            e.to_string().contains("in the form xxxxxxxx-"),
            "{bad}: {e}"
        );
    }
    let id = MessageUuid::from_bytes([7; 16]);
    assert_eq!(id.as_uuid().as_bytes(), &[7; 16]);
}

#[test]
fn entity_address() {
    let right = "b".repeat(244);
    accepts::<EntityAddress>(&[
        "ean.871685900012636543",
        "ea1.2026-11.example:a",
        &format!("ea1.2026-11.example:{right}"),
    ]);
    refuses::<EntityAddress>(&[
        "ea1.20x6-11.example:a",                  // year not digits
        "ea1.2026x11.example:a",                  // no dash
        "ea1.2026-1x.example:a",                  // month not digits
        "ea1.2026-11xexample:a",                  // no dot
        "ea1.2026-11.example:",                   // nothing after the colon
        &format!("ea1.2026-11.example:{right}b"), // 245 after the colon
        "ean.12345678901",                        // 11 digits
    ]);
}

#[test]
fn currency() {
    accepts::<Currency>(&["EUR"]);
    refuses::<Currency>(&["eur", "E1R", "EURO"]);
}

#[test]
fn decimals_name_the_lexical_problem() {
    for bad in ["1x", "x.1", "1.2.3", ""] {
        let e = bad.parse::<Amount>().unwrap_err();
        assert!(
            e.to_string().contains("is not a decimal number"),
            "{bad:?}: {e}"
        );
    }
    assert_eq!(
        "12.50".parse::<Amount>().unwrap().value(),
        "12.50".parse().unwrap()
    );
    assert_eq!(
        "0.5".parse::<ActivationFactor>().unwrap().value(),
        "0.5".parse().unwrap()
    );
}

#[cfg(feature = "cs1")]
#[test]
fn integers_and_positive_integers_say_which_is_wrong() {
    let with = |attr: &str, value: &str| {
        let inner = Message::from(flex_request()).encode().unwrap();
        let (start, end) = {
            let i = inner.find(&format!(" {attr}=\"")).unwrap() + attr.len() + 3;
            (i, inner[i..].find('"').unwrap() + i)
        };
        let doc = seal_raw(
            &format!("{}{value}{}", &inner[..start], &inner[end..]),
            DSO,
            "DSO",
        );
        open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap_err()
    };
    let e = with("MinPower", "1x");
    assert!(e.to_string().contains("is not an integer"), "{e}");
    let e = with("Start", "0");
    assert!(e.to_string().contains("is not a positive integer"), "{e}");
    assert_eq!(e.location(), Some("FlexRequest/ISP[1]/@Start"));
    let e = with("Version", "2.0.0");
    assert_eq!(e.location(), Some("FlexRequest/@Version"));
}

#[cfg(feature = "cs1")]
#[test]
fn a_metering_value_names_the_lexical_problem() {
    let inner = Message::from(metering()).encode().unwrap();
    let i = inner.find(" Value=\"").unwrap() + 8;
    let j = inner[i..].find('"').unwrap() + i;
    let doc = seal_raw(&format!("{}1x{}", &inner[..i], &inner[j..]), AGR, "AGR");
    let e = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
    assert!(e.to_string().contains("is not a decimal number"), "{e}");
}

#[cfg(feature = "cs1")]
#[test]
fn accessors_return_what_was_built() {
    let grid = DayGrid::new(
        "2026-12-01".parse().unwrap(),
        "Europe/Amsterdam".parse().unwrap(),
        IspDuration::PT15M,
    )
    .unwrap();
    assert_eq!(grid.period(), "2026-12-01".parse().unwrap());
    let key = dso_key().verifying_key();
    let debug = format!("{key:?}");
    assert!(
        debug.starts_with("VerifyingKey(") && debug.len() > 20,
        "{debug}"
    );
    assert_ne!(format!("{:?}", agr_key().verifying_key()), debug);

    let mut raw = dso_key().verifying_key().to_bytes().to_vec();
    raw.extend_from_slice(&[9; 32]);
    let txt = format!(
        "cs1.{}",
        base64::engine::general_purpose::STANDARD.encode(raw)
    );
    let keys: PublicKeys = txt.parse().unwrap();
    assert_eq!(keys.encryption(), &[9; 32]);
}

#[test]
fn limits_are_capped_and_reported() {
    assert_eq!(
        Limits::default().with_max_bytes(usize::MAX).max_bytes(),
        64 * 1024 * 1024
    );
    assert_eq!(Limits::default().max_depth(), 16);
    assert_eq!(Limits::default().max_elements(), 250_000);
}

// found while switching the loopback example to Endpoint. A price keeps the scale it
// is written with, so "180.00" goes on the wire as written (Shapeshifter requires the
// currency's minor digits, SH-02).
#[test]
fn an_amount_keeps_its_scale() {
    for (written, wire) in [
        ("95.00", "95.00"),
        ("125.5", "125.5"),
        ("1.50000", "1.5"),
        ("7", "7"),
    ] {
        let a: Amount = written.parse().unwrap();
        assert_eq!(a.to_string(), wire);
    }
    assert_eq!(
        "95.00".parse::<Amount>().unwrap(),
        "95".parse::<Amount>().unwrap()
    );
    let mut o = flex_offer();
    o.options[0].price = "180.00".parse().unwrap();
    let xml = Message::from(o).encode().unwrap();
    assert!(xml.contains(r#"Price="180.00""#), "{xml}");
}

#[test]
fn an_unknown_enumeration_value_lists_the_allowed_ones() {
    let e = "XYZ".parse::<Role>().unwrap_err();
    assert_eq!(e.kind(), RejectKind::Schema);
    assert!(
        e.to_string()
            .starts_with("`XYZ` is not one of: AGR, CRO, DSO. "),
        "{e}"
    );
}
