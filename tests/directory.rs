//! Participants, DNS names and the HTTP mapping (
//! UFTP App. 4).
#![cfg(feature = "cs1")]

mod common;

use base64::Engine as _;
use common::*;
use uftp::transport::{self, Delivery};
use uftp::*;

fn directory() -> Directory {
    Directory::new()
        .with(
            Participant::new(DSO.parse().unwrap(), Role::Dso, keys_of(&dso_key()))
                .with_endpoint("https://dso.example/shapeshifter/api/v3/message"),
        )
        .with(Participant::new(
            AGR.parse().unwrap(),
            Role::Agr,
            keys_of(&agr_key()),
        ))
}

#[test]
fn a_directory_is_the_key_lookup() {
    let dir = directory();
    let doc = seal(&flex_request().into(), Role::Dso, &dso_key())
        .unwrap()
        .to_xml();
    open(doc.as_bytes(), &OpenOptions::default(), |d, r| {
        dir.keys(d, r)
    })
    .unwrap();

    // The same domain under another role is unknown: 419.
    let mut order = flex_offer();
    order.header.meta.sender_domain = DSO.parse().unwrap();
    let forged = seal_raw(&Message::from(order).encode().unwrap(), DSO, "AGR");
    let e = open(forged.as_bytes(), &OpenOptions::default(), |d, r| {
        dir.keys(d, r)
    })
    .unwrap_err();
    assert_eq!(e.http_status(), 419, "{e}");
    assert_eq!(
        dir.get(&DSO.parse().unwrap(), Role::Dso)
            .unwrap()
            .endpoint
            .as_deref(),
        Some("https://dso.example/shapeshifter/api/v3/message")
    );
}

#[test]
fn either_key_of_a_rollover_verifies() {
    let next = SigningKey::from_seed(&[42; 32]);
    let p = Participant::new(DSO.parse().unwrap(), Role::Dso, keys_of(&dso_key()))
        .with_next_key(keys_of(&next))
        .unwrap();
    let dir = Directory::new().with(p.clone());
    for key in [dso_key(), next] {
        let doc = seal(&flex_request().into(), Role::Dso, &key)
            .unwrap()
            .to_xml();
        open(doc.as_bytes(), &OpenOptions::default(), |d, r| {
            dir.keys(d, r)
        })
        .unwrap();
    }
    // complete-protocol/SR-009: never more than two.
    assert!(
        p.with_next_key(keys_of(&SigningKey::from_seed(&[43; 32])))
            .is_err()
    );
    // A key not in the set does not verify.
    let doc = seal(
        &flex_request().into(),
        Role::Dso,
        &SigningKey::from_seed(&[44; 32]),
    )
    .unwrap()
    .to_xml();
    assert_eq!(
        open(doc.as_bytes(), &OpenOptions::default(), |d, r| dir
            .keys(d, r))
        .unwrap_err()
        .http_status(),
        401
    );
}

#[test]
fn dns_names() {
    // UFTP App. 4 §2
    let d: InternetDomain = "example.com".parse().unwrap();
    assert_eq!(dns::version_record(&d), "_usef.example.com");
    assert_eq!(dns::keys_record(&d, Role::Dso), "_dso._usef.example.com");
    assert_eq!(
        dns::endpoint_record(&d, Role::Agr),
        "_http._agr._usef.example.com"
    );
    assert_eq!(
        dns::authorization_record(&d, "energy.authority.test."),
        "_usef.example.com.energy.authority.test"
    );
}

#[test]
fn txt_keys_are_parsed_strictly() {
    // complete-protocol/SR-009
    let a = keys_of(&dso_key()).to_string();
    let b = keys_of(&agr_key()).to_string();
    assert_eq!(dns::parse_keys_txt(&a).unwrap().len(), 1);
    assert_eq!(
        dns::parse_keys_txt(&format!(" {a}  {b}\t")).unwrap().len(),
        2
    );
    assert!(dns::parse_keys_txt(&format!("{a} {b} {a}")).is_err());
    assert!(dns::parse_keys_txt("").is_err());
    let cs2 = format!(
        "cs2.{}",
        base64::engine::general_purpose::STANDARD.encode([1u8; 64])
    );
    assert!(dns::parse_keys_txt(&format!("{a} {cs2}")).is_err());
}

#[test]
fn request_headers_are_checked_before_the_body() {
    // complete-protocol/SR-007
    let limits = Limits::default();
    transport::check_request(Some(transport::CONTENT_TYPE), Some(1000), &limits).unwrap();
    transport::check_request(Some("text/xml"), Some(1000), &limits).unwrap();
    transport::check_request(Some(r#"TEXT/XML; Charset="UTF-8""#), Some(1), &limits).unwrap();

    let status = |ct, len| {
        transport::check_request(ct, len, &limits)
            .unwrap_err()
            .http_status()
    };
    assert_eq!(status(Some("text/xml"), None), 411);
    assert_eq!(status(Some("application/json"), Some(10)), 400);
    assert_eq!(status(Some("text/xml; charset=iso-8859-1"), Some(10)), 400);
    assert_eq!(status(None, Some(10)), 400);
    let over = u64::try_from(limits.max_bytes()).unwrap() + 1;
    assert_eq!(status(Some("text/xml"), Some(over)), 400);
}

#[test]
fn delivery_outcomes() {
    // UFTP App. 4 §3
    assert_eq!(Delivery::of(200), Delivery::Delivered);
    for s in [301, 404, 408, 419, 425, 429, 500, 503, 599, 100, 700] {
        assert_eq!(Delivery::of(s), Delivery::Retry, "{s}");
    }
    for s in [400, 401, 403, 411, 413] {
        assert_eq!(Delivery::of(s), Delivery::Failed, "{s}");
    }
    assert_eq!(transport::SPEC_PATH, "/USEF/2019/SignedMessage");
}

// the directory's own operations.
#[test]
fn a_directory_can_be_listed_and_changed() {
    let mut dir = directory();
    assert_eq!(dir.iter().count(), 2);
    let dso: InternetDomain = DSO.parse().unwrap();
    let removed = dir.remove(&dso, Role::Dso).expect("the DSO was there");
    assert_eq!(removed.keys(), &[keys_of(&dso_key())]);
    assert!(dir.remove(&dso, Role::Dso).is_none());
    assert_eq!(dir.iter().count(), 1);
    let e = dir.keys(&dso, Role::Dso).unwrap_err();
    assert_eq!(e.to_string(), "dso.example is not a known DSO");
}

#[test]
fn a_rollover_holds_two_keys_and_refuses_a_third() {
    let p = Participant::new(DSO.parse().unwrap(), Role::Dso, keys_of(&dso_key()))
        .with_next_key(keys_of(&agr_key()))
        .unwrap();
    assert_eq!(p.keys().len(), MAX_KEYS);
    let e = p.with_next_key(keys_of(&cro_key())).unwrap_err();
    assert!(e.to_string().contains("this one has 3"), "{e}");
}

#[test]
fn every_key_container_hands_over_its_keys() {
    let (a, b) = (keys_of(&dso_key()), keys_of(&agr_key()));
    assert_eq!(vec![a, b].into_keys(), vec![a, b]);
    assert_eq!([a, b].into_keys(), vec![a, b]);
    assert_eq!((&[a, b][..]).into_keys(), vec![a, b]);
    assert_eq!(a.into_keys(), vec![a]);
}
