//! Shared fixtures: keys, ids, one valid instance of every message, and an xmllint voter.
#![allow(dead_code)]

use std::fmt::Write as _;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use uftp::jiff::Timestamp;
use uftp::*;

pub const DSO: &str = "dso.example";
pub const AGR: &str = "agr.example";
pub const CRO: &str = "cro.example";

pub fn dso_key() -> SigningKey {
    SigningKey::from_seed(&[1; 32])
}
pub fn agr_key() -> SigningKey {
    SigningKey::from_seed(&[2; 32])
}
pub fn cro_key() -> SigningKey {
    SigningKey::from_seed(&[3; 32])
}
pub fn keys_of(k: &SigningKey) -> PublicKeys {
    k.public_keys([0; 32])
}

pub fn id(n: u8) -> MessageUuid {
    MessageUuid::from_bytes([n; 16])
}

pub fn now() -> Timestamp {
    "2026-11-30T12:00:00Z".parse().unwrap()
}

pub fn meta(from: &str, to: &str, n: u8) -> Metadata {
    Metadata::new(from.parse().unwrap(), to.parse().unwrap(), now(), id(n)).in_conversation(id(1))
}

pub fn header(from: &str, to: &str, n: u8, period: &str) -> FlexHeader {
    FlexHeader {
        meta: meta(from, to, n),
        isp_duration: IspDuration::PT15M,
        time_zone: "Europe/Amsterdam".parse().unwrap(),
        period: period.parse().unwrap(),
        congestion_point: "ean.871685900012636543".parse().unwrap(),
    }
}

pub fn span(start: u32, duration: u32) -> IspSpan {
    IspSpan::new(start, duration).unwrap()
}

pub fn flex_request() -> FlexRequest {
    FlexRequest {
        header: header(DSO, AGR, 1, "2026-12-01"),
        revision: 1,
        expiration: "2026-11-30T18:00:00Z".parse().unwrap(),
        contract_id: Some("C-7 <bilateral> & \"quoted\"\ttab\nline".into()),
        service_type: None,
        isps: vec![
            FlexRequestIsp {
                span: span(69, 8),
                disposition: Some(AvailableRequested::Requested),
                min_power: -500_000,
                max_power: 0,
            },
            FlexRequestIsp {
                span: span(77, 1),
                disposition: Some(AvailableRequested::Available),
                min_power: -100_000,
                max_power: 100_000,
            },
        ],
    }
}

pub fn flex_offer() -> FlexOffer {
    FlexOffer {
        header: header(AGR, DSO, 3, "2026-12-01"),
        expiration: "2026-11-30T17:00:00+01:00".parse().unwrap(),
        unsolicited: Some(false),
        flex_request_message_id: Some(id(1)),
        contract_id: None,
        d_prognosis_message_id: None,
        baseline_reference: Some("flex-baseline:xofy@1(x=4,y=5)".into()),
        currency: Currency::EUR,
        options: vec![OfferOption {
            option_reference: "A".into(),
            price: "125.5".parse().unwrap(),
            min_activation_factor: "0.5".parse().unwrap(),
            isps: vec![PowerIsp {
                span: span(69, 8),
                power: -400_000,
            }],
        }],
    }
}

pub fn flex_order() -> FlexOrder {
    FlexOrder {
        header: header(DSO, AGR, 5, "2026-12-01"),
        isps: vec![PowerIsp {
            span: span(69, 8),
            power: -400_000,
        }],
        unsolicited: None,
        flex_offer_message_id: Some(id(3)),
        service_type: None,
        contract_id: None,
        d_prognosis_message_id: None,
        baseline_reference: Some("flex-baseline:xofy@1(x=4,y=5)".into()),
        price: "125.5".parse().unwrap(),
        currency: Currency::EUR,
        order_reference: "ORD-2026-0001".into(),
        option_reference: Some("A".into()),
        activation_factor: ActivationFactor::FULL,
    }
}

pub fn flex_settlement() -> FlexSettlement {
    FlexSettlement {
        meta: meta(DSO, AGR, 7),
        result: AcceptedRejected::Accepted,
        rejection_reason: None,
        period_start: "2026-12-01".parse().unwrap(),
        period_end: "2026-12-31".parse().unwrap(),
        currency: Currency::EUR,
        order_settlements: vec![FlexOrderSettlement {
            order_reference: Some("ORD-2026-0001".into()),
            period: "2026-12-01".parse().unwrap(),
            contract_id: None,
            d_prognosis_message_id: None,
            baseline_reference: Some("flex-baseline:xofy@1(x=4,y=5)".into()),
            congestion_point: "ean.871685900012636543".parse().unwrap(),
            price: "125.5".parse().unwrap(),
            penalty: "10".parse().unwrap(),
            net_settlement: "115.5".parse().unwrap(),
            isps: vec![SettlementIsp {
                span: span(69, 8),
                baseline_power: 600_000,
                ordered_flex_power: -400_000,
                actual_power: 250_000,
                delivered_flex_power: -350_000,
                power_deficiency: 50_000,
            }],
        }],
        contract_settlements: vec![ContractSettlement {
            contract_id: Some("C-7".into()),
            periods: vec![ContractSettlementPeriod {
                period: "2026-12-01".parse().unwrap(),
                isps: vec![ContractSettlementIsp {
                    span: span(69, 8),
                    reserved_power: 500_000,
                    requested_power: Some(400_000),
                    available_power: None,
                    offered_power: Some(400_000),
                    ordered_power: Some(400_000),
                }],
            }],
        }],
    }
}

pub fn d_prognosis() -> DPrognosis {
    DPrognosis {
        header: header(AGR, DSO, 9, "2026-10-25"),
        revision: 3,
        isps: vec![PowerIsp {
            span: span(1, 100),
            power: 120_000,
        }],
    }
}

pub fn reservation_update() -> FlexReservationUpdate {
    FlexReservationUpdate {
        header: header(DSO, AGR, 11, "2026-03-29"),
        contract_id: "C-7".into(),
        reference: "R-1".into(),
        isps: vec![PowerIsp {
            span: span(1, 92),
            power: 0,
        }],
    }
}

pub fn revocation() -> FlexOfferRevocation {
    FlexOfferRevocation {
        meta: meta(AGR, DSO, 13),
        flex_offer_message_id: id(3),
    }
}

pub fn test_message() -> TestMessage {
    TestMessage {
        meta: meta(DSO, AGR, 15),
    }
}

pub fn tz() -> TimeZoneName {
    "Europe/Amsterdam".parse().unwrap()
}

pub fn ea(s: &str) -> EntityAddress {
    s.parse().unwrap()
}

pub fn date(s: &str) -> uftp::jiff::civil::Date {
    s.parse().unwrap()
}

pub fn agr_portfolio_update() -> AgrPortfolioUpdate {
    AgrPortfolioUpdate {
        meta: meta(AGR, CRO, 17),
        time_zone: tz(),
        connections: vec![
            PortfolioConnection {
                entity_address: ea("ean.871685900000000001"),
                start_period: date("2026-12-01"),
                end_period: None,
            },
            PortfolioConnection {
                entity_address: ea("ean.871685900000000002"),
                start_period: date("2026-12-01"),
                end_period: Some(date("2027-12-31")),
            },
        ],
    }
}

pub fn agr_portfolio_query() -> AgrPortfolioQuery {
    AgrPortfolioQuery {
        meta: meta(AGR, CRO, 19),
        time_zone: tz(),
        period: date("2026-12-01"),
    }
}

pub fn dso_views() -> Vec<DsoView> {
    vec![DsoView {
        portfolios: vec![DsoPortfolio {
            dso_domain: DSO.parse().unwrap(),
            congestion_points: vec![PortfolioCongestionPoint {
                entity_address: ea("ean.871685900012636543"),
                mutex_offers_supported: true,
                day_ahead_redispatch_by: RedispatchBy::Dso,
                intraday_redispatch_by: Some(RedispatchBy::Agr),
                connections: vec![ea("ean.871685900000000001")],
            }],
        }],
        connections: vec![ea("ean.871685900000000002")],
    }]
}

pub fn dso_portfolio_update() -> DsoPortfolioUpdate {
    DsoPortfolioUpdate {
        meta: meta(DSO, CRO, 21),
        time_zone: tz(),
        congestion_points: vec![DsoCongestionPoint {
            entity_address: ea("ean.871685900012636543"),
            start_period: date("2026-12-01"),
            end_period: None,
            mutex_offers_supported: false,
            day_ahead_redispatch_by: RedispatchBy::Dso,
            intraday_redispatch_by: None,
            connections: vec![PortfolioConnection {
                entity_address: ea("ean.871685900000000001"),
                start_period: date("2026-12-01"),
                end_period: None,
            }],
        }],
    }
}

pub fn dso_portfolio_query() -> DsoPortfolioQuery {
    DsoPortfolioQuery {
        meta: meta(DSO, CRO, 23),
        time_zone: tz(),
        period: date("2026-12-01"),
        entity_address: ea("ean.871685900012636543"),
    }
}

pub fn queried_point() -> QueriedCongestionPoint {
    QueriedCongestionPoint {
        entity_address: ea("ean.871685900012636543"),
        connections: vec![
            QueriedConnection {
                entity_address: ea("ean.871685900000000001"),
                agr_domain: Some(AGR.parse().unwrap()),
            },
            QueriedConnection {
                entity_address: ea("ean.871685900000000003"),
                agr_domain: None,
            },
        ],
    }
}

pub fn metering() -> Metering {
    Metering {
        meta: meta(AGR, DSO, 25),
        revision: 1,
        isp_duration: IspDuration::PT15M,
        time_zone: tz(),
        currency: None,
        period: date("2026-12-01"),
        ean: "E871685900000000001".parse().unwrap(),
        profiles: vec![
            MeteringProfile {
                profile_type: MeteringProfileType::Power,
                unit: MeteringUnit::Kw,
                isps: vec![
                    MeteringIsp {
                        start: 1,
                        value: "12.5".parse().unwrap(),
                    },
                    MeteringIsp {
                        start: 96,
                        value: "-3".parse().unwrap(),
                    },
                ],
            },
            MeteringProfile {
                profile_type: MeteringProfileType::ImportEnergy,
                unit: MeteringUnit::Kwh,
                isps: vec![MeteringIsp {
                    start: 1,
                    value: "3.125".parse().unwrap(),
                }],
            },
        ],
    }
}

fn acc(n: u8) -> Reply {
    Reply::accepted(id(n), now())
}

/// One valid instance of each of the 26 message types, with the role that sends it.
pub fn all_messages() -> Vec<(Message, Role)> {
    let req = flex_request();
    let off = flex_offer();
    let ord = flex_order();
    let set = flex_settlement();
    let dp = d_prognosis();
    let ru = reservation_update();
    let rv = revocation();
    let tm = test_message();
    let apu = agr_portfolio_update();
    let apq = agr_portfolio_query();
    let dpu = dso_portfolio_update();
    let dpq = dso_portfolio_query();
    let mt = metering();
    vec![
        (apu.reply(acc(18)).into(), Role::Cro),
        (apu.into(), Role::Agr),
        (apq.reply(acc(20), dso_views()).into(), Role::Cro),
        (apq.into(), Role::Agr),
        (dpu.reply(acc(22)).into(), Role::Cro),
        (dpu.into(), Role::Dso),
        (dpq.reply(acc(24), Some(queried_point())).into(), Role::Cro),
        (dpq.into(), Role::Dso),
        (mt.reply(acc(26)).into(), Role::Dso),
        (mt.into(), Role::Agr),
        (tm.reply(id(16), now()).into(), Role::Agr),
        (tm.into(), Role::Dso),
        (
            dp.reply(
                acc(10),
                vec![FlexOrderStatus {
                    flex_order_message_id: id(5),
                    is_validated: true,
                }],
            )
            .into(),
            Role::Dso,
        ),
        (dp.into(), Role::Agr),
        (ru.reply(acc(12)).into(), Role::Agr),
        (ru.into(), Role::Dso),
        (
            req.reply(Reply::rejected(
                id(2),
                now(),
                "Congestion point unknown & <closed>",
            ))
            .into(),
            Role::Agr,
        ),
        (req.into(), Role::Dso),
        (off.reply(acc(4)).into(), Role::Dso),
        (off.into(), Role::Agr),
        (rv.reply(acc(14)).into(), Role::Dso),
        (rv.into(), Role::Agr),
        (ord.reply(acc(6)).into(), Role::Agr),
        (ord.into(), Role::Dso),
        (
            set.reply(
                acc(8),
                vec![FlexOrderSettlementStatus {
                    order_reference: Some("ORD-2026-0001".into()),
                    disposition: AcceptedDisputed::Disputed,
                    dispute_reason: Some("Baseline differs".into()),
                }],
            )
            .into(),
            Role::Agr,
        ),
        (set.into(), Role::Dso),
    ]
}

/// Opens with a lookup that knows the two fixture participants.
pub fn lookup(domain: &InternetDomain, role: Role) -> Result<PublicKeys, KeyLookupError> {
    match (domain.as_str(), role) {
        (DSO, Role::Dso) => Ok(keys_of(&dso_key())),
        (AGR, Role::Agr) => Ok(keys_of(&agr_key())),
        (CRO, Role::Cro) => Ok(keys_of(&cro_key())),
        _ => Err(KeyLookupError(format!("{domain} is not a known {role}"))),
    }
}

pub fn key_for(role: Role) -> SigningKey {
    match role {
        Role::Dso => dso_key(),
        Role::Agr => agr_key(),
        Role::Cro => cro_key(),
    }
}

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A schema that includes all five 3.1.0 XSDs. No role schema includes the metering XSD
/// (SS-13), so the tests build their own.
fn all_schemas() -> std::path::PathBuf {
    static PATH: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("uftp-xsd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let xsd = concat!(env!("CARGO_MANIFEST_DIR"), "/xsd");
        let mut includes = String::new();
        for n in ["agr-dso", "agr-cro", "cro-dso", "metering"] {
            let _ = write!(includes, r#"<xs:include schemaLocation="{xsd}/UFTP-{n}.xsd"/>"#);
        }
        let path = dir.join("UFTP-all.xsd");
        std::fs::write(
            &path,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?><xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" elementFormDefault="qualified" attributeFormDefault="unqualified">{includes}</xs:schema>"#
            ),
        )
        .unwrap();
        path
    })
    .clone()
}

/// Runs xmllint; `Some(true)` valid, `Some(false)` invalid, `None` when xmllint is missing.
pub fn xmllint(xml: &str) -> Option<bool> {
    let dir = std::env::temp_dir().join("uftp-xsd-check");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!(
        "{}-{}.xml",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&file, xml).unwrap();
    let out = Command::new("xmllint")
        .args(["--noout", "--schema"])
        .arg(all_schemas())
        .arg(&file)
        .output();
    let _ = std::fs::remove_file(&file);
    match out {
        Ok(o) => Some(o.status.success()),
        Err(e) if std::env::var_os("UFTP_REQUIRE_XMLLINT").is_some() => {
            panic!("xmllint required but not available: {e}")
        }
        Err(_) => None,
    }
}

/// Validates `xml` against the pinned UFTP 3.1.0 XSDs with xmllint, an independent voter.
/// Returns `false` (and prints why) if xmllint is unavailable and not required.
pub fn xsd_valid(xml: &str) -> bool {
    let required = std::env::var_os("UFTP_REQUIRE_XMLLINT").is_some();
    let dir = std::env::temp_dir().join("uftp-xsd-check");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!(
        "{}-{}.xml",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&file, xml).unwrap();
    let out = Command::new("xmllint")
        .args(["--noout", "--schema"])
        .arg(all_schemas())
        .arg(&file)
        .output();
    let _ = std::fs::remove_file(&file);
    match out {
        Ok(o) if o.status.success() => true,
        Ok(o) => panic!(
            "xmllint rejected:\n{xml}\n{}",
            String::from_utf8_lossy(&o.stderr)
        ),
        Err(e) if !required => {
            eprintln!(
                "SKIPPED XSD validation: xmllint not available ({e}); set UFTP_REQUIRE_XMLLINT=1 to fail instead"
            );
            false
        }
        Err(e) => panic!("xmllint required but not available: {e}"),
    }
}

/// Signs `inner` exactly as given with the fixture key of `role` ("DSO", "AGR", "CRO") and
/// wraps it, bypassing `seal`'s checks.
pub fn seal_raw(inner: &str, domain: &str, role: &str) -> String {
    use base64::Engine as _;
    use ed25519_dalek::Signer as _;
    let seed: [u8; 32] = match role {
        "DSO" => [1; 32],
        "AGR" => [2; 32],
        _ => [3; 32],
    };
    let k = ed25519_dalek::SigningKey::from_bytes(&seed);
    let mut body = k.sign(inner.as_bytes()).to_bytes().to_vec();
    body.extend_from_slice(inner.as_bytes());
    format!(
        r#"<SignedMessage SenderDomain="{domain}" SenderRole="{role}" Body="{}"/>"#,
        base64::engine::general_purpose::STANDARD.encode(body)
    )
}
