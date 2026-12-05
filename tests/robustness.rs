//! The decoder never panics and never accepts garbage, whatever the bytes. The bytes are
//! signed correctly, so they reach the inner decoder (the worst case: the signature holds).
#![cfg(feature = "cs1")]

mod common;

use base64::Engine as _;
use common::*;
use ed25519_dalek::Signer as _;
use proptest::prelude::*;
use uftp::*;

fn wrap_signed(inner: &[u8]) -> String {
    let k = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let mut body = k.sign(inner).to_bytes().to_vec();
    body.extend_from_slice(inner);
    format!(
        r#"<SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body="{}"/>"#,
        base64::engine::general_purpose::STANDARD.encode(body)
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_wrapper_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = open(&bytes, &OpenOptions::default(), lookup);
    }

    #[test]
    fn arbitrary_signed_bodies_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let r = open(wrap_signed(&bytes).as_bytes(), &OpenOptions::default(), lookup);
        prop_assert!(r.is_err());
    }

    #[test]
    fn mutated_valid_messages_never_panic(pos in any::<prop::sample::Index>(), byte in any::<u8>()) {
        let mut xml = Message::from(flex_request()).encode().unwrap().into_bytes();
        let i = pos.index(xml.len());
        xml[i] = byte;
        let _ = open(wrap_signed(&xml).as_bytes(), &OpenOptions::default(), lookup);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn free_text_is_refused_or_round_trips(text in any::<String>()) {
        // complete-protocol/SR-006: never a signed document a parser refuses.
        let mut r = flex_request();
        r.contract_id = Some(text.clone());
        let m = Message::from(r);
        match m.encode() {
            Ok(_) => {
                let doc = seal(&m, Role::Dso, &dso_key()).unwrap().to_xml();
                prop_assert_eq!(open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap().into_message(), m);
            }
            Err(e) => {
                prop_assert!(text.chars().any(|c| matches!(c, '\u{0}'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')), "{e}");
                prop_assert_eq!(e.location(), Some("FlexRequest/@ContractID"));
            }
        }
    }
}

#[test]
fn a_control_character_is_refused_on_encode() {
    // complete-protocol/SR-006
    let mut r = flex_request();
    r.contract_id = Some("C\u{1}7".into());
    let e = Message::from(r).encode().unwrap_err();
    assert_eq!(e.location(), Some("FlexRequest/@ContractID"));
    assert!(e.message().contains("U+0001"), "{e}");
}

#[test]
fn a_character_reference_to_nul_is_refused_on_decode() {
    // complete-protocol/SR-006
    let xml = Message::from(flex_request()).encode().unwrap().replacen(
        r#"ContractID="C-7"#,
        r#"ContractID="&#0;C-7"#,
        1,
    );
    assert!(xml.contains("&#0;"));
    let e = open(
        wrap_signed(xml.as_bytes()).as_bytes(),
        &OpenOptions::default(),
        lookup,
    )
    .unwrap_err();
    assert_eq!(e.http_status(), 400, "{e}");
}

#[test]
fn one_megabyte_document_is_fast() {
    // a 1 MB document is refused or decoded in under 100 ms (release builds are far
    // faster; this bound holds in debug builds on a laptop with margin).
    let mut s = flex_settlement();
    let isp = s.order_settlements[0].isps[0];
    let template = s.order_settlements[0].clone();
    s.order_settlements = (0..1500)
        .map(|i| {
            let mut o = template.clone();
            o.order_reference = Some(format!("ORD-{i}"));
            o.isps = vec![isp];
            o
        })
        .collect();
    let doc = seal(&s.into(), Role::Dso, &dso_key()).unwrap().to_xml();
    assert!(doc.len() > 600_000, "{}", doc.len());
    let t = std::time::Instant::now();
    let opened = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap();
    let elapsed = t.elapsed();
    assert_eq!(opened.message().type_name(), "FlexSettlement");
    let limit = if cfg!(debug_assertions) { 2000 } else { 100 };
    assert!(
        elapsed.as_millis() < limit,
        "{} bytes took {elapsed:?}",
        doc.len()
    );
}

/// Writes the fuzz seed corpus: one signed-inner seed (role byte + inner XML) and one
/// whole document per message type. `UFTP_WRITE_FUZZ_SEEDS=1 cargo test --test robustness
/// write_fuzz_seeds -- --ignored`.
#[test]
#[ignore = "writes fuzz/corpus; run on demand"]
fn write_fuzz_seeds() {
    if std::env::var_os("UFTP_WRITE_FUZZ_SEEDS").is_none() {
        return;
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fuzz/corpus");
    let (signed, whole, plain) = (
        root.join("open_signed"),
        root.join("open_document"),
        root.join("decode"),
    );
    for dir in [&signed, &whole, &plain] {
        std::fs::create_dir_all(dir).unwrap();
    }
    for (message, role) in all_messages() {
        let pick = match role {
            Role::Dso => 0u8,
            Role::Agr => 1,
            Role::Cro => 2,
        };
        let xml = message.encode().unwrap();
        std::fs::write(plain.join(message.type_name()), &xml).unwrap();
        let mut seed = vec![pick];
        seed.extend_from_slice(xml.as_bytes());
        std::fs::write(signed.join(message.type_name()), seed).unwrap();
        let document = seal(&message, role, &key_for(role)).unwrap().to_xml();
        std::fs::write(whole.join(message.type_name()), document).unwrap();
    }
}

// --- refusals are safe to log ---------------------------------------------------

/// The FlexRequest fixture with `value` as its inner MessageID, XML-escaped so that
/// every character, controls included, reaches the decoder.
fn with_message_id(value: &str) -> String {
    let escaped: String = value
        .chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '"' => "&quot;".into(),
            c if (c as u32) < 0x20 || c == '\u{7f}' => format!("&#{};", c as u32),
            c => c.to_string(),
        })
        .collect();
    let inner = Message::from(flex_request()).encode().unwrap();
    let id = flex_request().header.meta.message_id.to_string();
    seal_raw(&inner.replace(&id, &escaped), DSO, "DSO")
}

fn refusal(value: &str) -> String {
    open(
        with_message_id(value).as_bytes(),
        &OpenOptions::default(),
        lookup,
    )
    .unwrap_err()
    .to_string()
}

#[test]
fn a_newline_in_a_value_is_shown_escaped() {
    // readable-refusals/SR-001
    let text = refusal("x\nFORGED");
    assert!(!text.contains('\n') && !text.contains('\r'), "{text}");
    assert!(text.contains(r"`x\nFORGED`"), "{text}");
}

#[test]
fn a_huge_value_is_cut() {
    // readable-refusals/SR-002
    let text = refusal(&"y".repeat(200_000));
    assert!(text.len() < 300, "{} bytes", text.len());
    assert!(text.contains(&format!("`{}…`", "y".repeat(64))), "{text}");
}

#[test]
fn a_bidi_override_in_a_header_is_shown_escaped() {
    // readable-refusals/SR-001
    let e = transport::check_request(Some("text/\u{202e}lmx"), Some(10), &Limits::default())
        .unwrap_err();
    let text = e.to_string();
    assert!(!text.contains('\u{202e}'), "{text}");
    assert!(text.contains(r"\u{202e}"), "{text}");
}

#[test]
fn a_foreign_root_name_is_cut() {
    // readable-refusals/SR-002: names are received text too.
    let doc = format!("<{}/>", "R".repeat(10_000));
    let text = open(doc.as_bytes(), &OpenOptions::default(), lookup)
        .unwrap_err()
        .to_string();
    assert!(text.len() < 300, "{} bytes: {text}", text.len());
}

/// Text made of the characters whose escapes are longest, which `any::<String>()` almost
/// never generates in a run.
fn escape_heavy() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop::sample::select(vec![
            '\u{202e}', '\u{2066}', '\u{85}', '\u{1}', '`', '🔌', 'a',
        ]),
        0..300,
    )
    .prop_map(|v| v.into_iter().collect())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, ..ProptestConfig::default() })]

    #[test]
    fn no_refusal_has_a_line_break_or_exceeds_512_bytes(
        value in prop_oneof![any::<String>(), escape_heavy()],
        ct in prop_oneof![any::<String>(), escape_heavy()],
    ) {
        // readable-refusals/SR-001, SR-002
        if let Err(e) = open(with_message_id(&value).as_bytes(), &OpenOptions::default(), lookup) {
            let text = e.to_string();
            prop_assert!(text.len() <= 512, "{} bytes", text.len());
            prop_assert!(!text.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{85}']), "{text:?}");
        }
        if let Err(e) = transport::check_request(Some(&ct), Some(10), &Limits::default()) {
            let text = e.to_string();
            prop_assert!(text.len() <= 512, "{} bytes", text.len());
            prop_assert!(!text.contains(['\n', '\r', '\u{2028}', '\u{2029}', '\u{85}']), "{text:?}");
        }
    }
}

// Unknown attributes and elements are refused.
#[test]
fn every_type_refuses_an_undeclared_attribute_and_element() {
    for (m, role) in all_messages() {
        let name = m.type_name();
        let xml = m.encode().unwrap();
        let root = format!("<{name} ");
        let at = xml.find(&root).unwrap() + root.len();
        let with_attr = format!("{}Bogus=\"1\" {}", &xml[..at], &xml[at..]);
        let doc = seal_raw(
            &with_attr,
            &m.meta().sender_domain.to_string(),
            &role.to_string(),
        );
        let e = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
        assert_eq!(e.kind(), RejectKind::Schema, "{name}: {e}");
        assert_eq!(
            e.location(),
            Some(format!("{name}/@Bogus").as_str()),
            "{name}: {e}"
        );

        // A child element in no namespace that the type does not define.
        let close = xml[at..].find('>').unwrap() + at;
        let with_child = if xml.as_bytes()[close - 1] == b'/' {
            format!(
                "{}><Bogus/></{name}>{}",
                &xml[..close - 1],
                &xml[close + 1..]
            )
        } else {
            format!("{}<Bogus/>{}", &xml[..=close], &xml[close + 1..])
        };
        let doc = seal_raw(
            &with_child,
            &m.meta().sender_domain.to_string(),
            &role.to_string(),
        );
        let e = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
        assert_eq!(e.kind(), RejectKind::Schema, "{name}: {e}");
        assert!(e.to_string().contains("<Bogus>"), "{name}: {e}");
    }
}

// Every type with ISPs applies the ISP rules, not only FlexRequest.
#[test]
fn every_type_with_isps_refuses_a_conflict_and_an_isp_past_the_day() {
    let mut checked = Vec::new();
    for (m, role) in all_messages() {
        let name = m.type_name();
        let xml = m.encode().unwrap();
        let Some(start) = xml.find("<ISP ") else {
            continue;
        };
        let end = xml[start..].find("/>").unwrap() + start + 2;
        let isp = &xml[start..end];
        let (domain, role) = (m.meta().sender_domain.to_string(), role.to_string());
        let reason_of = |inner: &str| {
            let doc = seal_raw(inner, &domain, &role);
            open(doc.as_bytes(), &OpenOptions::default(), lookup)
                .unwrap_err()
                .reason()
                .cloned()
        };
        let twice = format!("{}{isp}{}", &xml[..start], &xml[start..]);
        assert_eq!(
            reason_of(&twice),
            Some(RejectionReason::IspConflict),
            "{name}"
        );
        let past = isp.replacen(
            &isp[isp.find("Start=\"").unwrap()..]
                [..isp[isp.find("Start=\"").unwrap() + 7..].find('"').unwrap() + 8],
            "Start=\"200\"",
            1,
        );
        let late = format!("{}{past}{}", &xml[..start], &xml[end..]);
        if name == "FlexSettlement" {
            // SS-20: no TimeZone or ISP-Duration in the message; the market reads it.
            let doc = seal_raw(&late, &domain, &role);
            let opened = open(doc.as_bytes(), &OpenOptions::default(), lookup).unwrap();
            let market = Market {
                isp_duration: IspDuration::PT15M,
                time_zone: "Europe/Amsterdam".parse().unwrap(),
            };
            let e = market.check(opened.message()).unwrap_err();
            assert_eq!(e.reason(), Some(&RejectionReason::IspsOutOfBounds), "{e}");
            market.check(&m).unwrap();
        } else {
            assert_eq!(
                reason_of(&late),
                Some(RejectionReason::IspsOutOfBounds),
                "{name}"
            );
        }
        checked.push(name);
    }
    assert!(checked.len() >= 6, "{checked:?}");
}

#[test]
fn a_settled_day_outside_the_settlement_period_is_refused() {
    let mut s = flex_settlement();
    s.order_settlements[0].period = "2027-01-01".parse().unwrap();
    let e = Message::from(s).validate().unwrap_err();
    assert_eq!(e.reason(), Some(&RejectionReason::PeriodOutOfBounds));
    assert_eq!(
        e.location(),
        Some("FlexSettlement/FlexOrderSettlement[1]/@Period")
    );
    let mut c = flex_settlement();
    c.contract_settlements[0].periods[0].period = "2026-11-30".parse().unwrap();
    let e = Message::from(c).validate().unwrap_err();
    assert_eq!(
        e.location(),
        Some("FlexSettlement/ContractSettlement[1]/Period[1]/@Period")
    );
}

// --- reader boundaries ---------------------------------------

fn wrapper_error(doc: &str, limits: Limits) -> Rejection {
    open(
        doc.as_bytes(),
        &OpenOptions::default().with_limits(limits),
        lookup,
    )
    .unwrap_err()
}

#[test]
fn element_and_depth_limits_are_exact() {
    // A document of 3 elements, 3 levels deep, that fails later for another reason.
    let doc = "<SignedMessage><a><b/></a></SignedMessage>";
    let at = |e: usize, d: usize| Limits::default().with_max_elements(e).with_max_depth(d);
    assert_ne!(wrapper_error(doc, at(3, 3)).kind(), RejectKind::Limits);
    let e = wrapper_error(doc, at(2, 3));
    assert_eq!(e.kind(), RejectKind::Limits);
    assert!(e.to_string().contains("more than 2 elements"), "{e}");
    let e = wrapper_error(doc, at(3, 2));
    assert!(e.to_string().contains("deeper than 2 levels"), "{e}");
}

#[test]
fn declarations_text_and_prefixes_out_of_place_are_refused() {
    let any = Limits::default();
    let e = wrapper_error(r#"<SignedMessage/><?xml version="1.0"?>"#, any);
    assert!(e.to_string().contains("not at the start"), "{e}");
    let e = wrapper_error("<![CDATA[x]]><SignedMessage/>", any);
    assert!(e.to_string().contains("text where UFTP allows none"), "{e}");
    let e = wrapper_error("<p:SignedMessage/>", any);
    assert!(e.to_string().contains("not bound to a namespace"), "{e}");
}

#[test]
fn a_body_shorter_than_a_signature_is_refused_and_a_bare_signature_verifies() {
    use base64::engine::general_purpose::STANDARD;
    let wrap = |body: &[u8]| {
        format!(
            r#"<SignedMessage SenderDomain="dso.example" SenderRole="DSO" Body="{}"/>"#,
            STANDARD.encode(body)
        )
    };
    let e = open(wrap(&[1; 10]).as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Signature);
    // crypto_sign of an empty message is exactly 64 bytes: it verifies, then the empty
    // inner document is refused as XML.
    let k = ed25519_dalek::SigningKey::from_bytes(&[1; 32]);
    let sig = k.sign(b"").to_bytes();
    let e = open(wrap(&sig).as_bytes(), &OpenOptions::default(), lookup).unwrap_err();
    assert_ne!(e.kind(), RejectKind::Signature, "{e}");
}

#[test]
fn a_run_of_bidi_controls_keeps_the_refusal_under_512_bytes() {
    // settle-phase/SR-003: each U+202E escapes to eight bytes.
    for c in ['\u{202e}', '\u{2066}', '\u{85}', '`'] {
        let value = c.to_string().repeat(200);
        let e = open(
            with_message_id(&value).as_bytes(),
            &OpenOptions::default(),
            lookup,
        )
        .unwrap_err();
        let text = e.to_string();
        assert!(text.len() <= 512, "{c:?}: {} bytes", text.len());
    }
}

#[test]
fn a_power_outside_i64_is_refused_at_its_path_never_clamped() {
    // settle-phase US3: xs:integer is unbounded; uftp reads powers into i64.
    let xml = Message::from(flex_settlement()).encode().unwrap();
    for (value, fits) in [
        ("9223372036854775807", true),
        ("9223372036854775808", false),
        ("-9223372036854775809", false),
    ] {
        let tampered = xml.replace(
            "DeliveredFlexPower=\"-350000\"",
            &format!("DeliveredFlexPower=\"{value}\""),
        );
        assert_ne!(tampered, xml);
        let doc = seal_raw(&tampered, DSO, "DSO");
        let r = open(doc.as_bytes(), &OpenOptions::default(), lookup);
        if fits {
            let m: FlexSettlement = r.unwrap().into_message().try_into().unwrap();
            assert_eq!(
                m.order_settlements[0].isps[0].delivered_flex_power,
                i64::MAX
            );
        } else {
            let e = r.unwrap_err();
            assert_eq!(
                e.location(),
                Some("FlexSettlement/FlexOrderSettlement[1]/ISP[1]/@DeliveredFlexPower"),
                "{e}"
            );
            assert!(e.to_string().contains("is out of range"), "{e}");
        }
    }
}
