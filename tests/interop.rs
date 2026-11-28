//! Differential conformance with LF Energy's shapeshifter-core 3.2.2: an independent
//! implementation votes on what uftp writes and decides. The tests are ignored: they need
//! the harness in `interop/`.
//!
//! ```sh
//! UFTP_INTEROP_DIR=interop/work cargo test --test interop write -- --ignored
//! interop/run.sh
//! UFTP_INTEROP_DIR=interop/work cargo test --test interop -- --ignored --skip write
//! ```

mod common;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use common::*;
use uftp::*;

fn work() -> PathBuf {
    std::env::var_os("UFTP_INTEROP_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("interop/work"),
        PathBuf::from,
    )
}

fn file_name(index: usize, m: &Message) -> String {
    format!("{:02}-{}.xml", index + 1, m.type_name())
}

/// Where Shapeshifter 3.2.2 and uftp disagree, and whose the fault is. Every type not
/// listed must be accepted, and its re-signed copy must open in uftp unchanged.
fn expected_disagreements() -> BTreeMap<&'static str, (&'static str, &'static str)> {
    BTreeMap::from([(
        "Metering",
        // Theirs: the library ships UFTP-metering.xsd with EAN `[Ee][0-9]{16}`; the pinned
        // specification has `{18}`, the length of a GSRN connection code.
        ("[Ee][0-9]{16}", "SS-21"),
    )])
}

/// What Shapeshifter's round trip does to a message it accepts, where that is its bug.
/// Theirs, SH-04: JAXB writes a TAB inside an attribute value unescaped, and attribute-value
/// normalisation (XML 1.0 §3.3.3) turns it into a space in every conforming parser.
fn after_shapeshifter(m: &Message) -> Message {
    let mut m = m.clone();
    if let Message::FlexRequest(r) = &mut m
        && let Some(c) = &mut r.contract_id
    {
        *c = c.replace('\t', " ");
    }
    m
}

#[test]
#[ignore = "writes the harness input; see interop/README.md"]
fn write() {
    let dir = work().join("uftp");
    std::fs::create_dir_all(&dir).unwrap();
    for (i, (m, role)) in all_messages().into_iter().enumerate() {
        let doc = seal(&m, role, &key_for(role)).unwrap().to_xml();
        std::fs::write(dir.join(file_name(i, &m)), doc).unwrap();
    }
    let mut keys = String::new();
    for role in [Role::Dso, Role::Agr, Role::Cro] {
        let key = key_for(role);
        let public = key.verifying_key().to_bytes();
        // libsodium's secret key: the 32-byte seed followed by the public key.
        let seed: [u8; 32] = match role {
            Role::Dso => [1; 32],
            Role::Agr => [2; 32],
            Role::Cro => [3; 32],
        };
        let secret = [seed.as_slice(), public.as_slice()].concat();
        writeln!(
            keys,
            "{role}.public={}\n{role}.secret={}",
            STANDARD.encode(public),
            STANDARD.encode(secret)
        )
        .unwrap();
    }
    std::fs::write(work().join("keys.properties"), keys).unwrap();
}

#[test]
#[ignore = "reads the harness output; see interop/README.md"]
fn check() {
    // shapeshifter-conformance/SR-002: tampered copies refused; every re-signed copy is
    // compared with the message uftp wrote.
    let verdicts =
        std::fs::read_to_string(work().join("verdicts.tsv")).expect("run interop/run.sh first");
    let verdicts: BTreeMap<&str, (&str, &str, &str)> = verdicts
        .lines()
        .map(|l| {
            let mut f = l.splitn(4, '\t');
            let name = f.next().unwrap();
            let rest = (f.next().unwrap(), f.next().unwrap(), f.next().unwrap_or(""));
            (name, rest)
        })
        .collect();
    let expected = expected_disagreements();
    let mut problems = Vec::new();
    let mut agreed = 0;
    for (i, (m, _)) in all_messages().into_iter().enumerate() {
        let name = file_name(i, &m);
        let Some(&(outcome, stage, text)) = verdicts.get(name.as_str()) else {
            problems.push(format!("{name}: no verdict"));
            continue;
        };
        match (outcome, expected.get(m.type_name())) {
            ("ok", None) => {
                // Shapeshifter re-serialised and re-signed it: uftp must read the same message.
                let doc = std::fs::read(work().join("shapeshifter").join(&name)).unwrap();
                match open(&doc, &OpenOptions::default(), lookup) {
                    Ok(o) if o.message() == &after_shapeshifter(&m) => agreed += 1,
                    Ok(o) => problems.push(format!("{name}: opened as {:?}", o.message())),
                    Err(e) => {
                        problems.push(format!("{name}: uftp refuses Shapeshifter's copy: {e}"));
                    }
                }
                let tampered = verdicts.get(format!("{name}.tampered").as_str());
                if tampered.map(|t| (t.0, t.1)) != Some(("fail", "verify")) {
                    problems.push(format!(
                        "{name}: a tampered copy was not refused: {tampered:?}"
                    ));
                }
            }
            ("fail", Some((needle, _note))) if text.contains(needle) || stage.contains(needle) => {}
            (o, e) => problems.push(format!(
                "{name}: Shapeshifter says {o} at {stage}: {text}; expected {e:?}"
            )),
        }
    }
    assert!(
        problems.is_empty(),
        "{agreed} agreed; disagreements:\n{}",
        problems.join("\n")
    );
    assert_eq!(agreed + expected.len(), 26);
}

// --- Shapeshifter's validators vote on uftp's rules ------------------------------

/// A rule case: the message, who signs it, the messages it references, and (for cases
/// the typed API cannot build) its inner XML.
struct Case {
    name: &'static str,
    message: Message,
    role: Role,
    refs: Vec<Message>,
    raw: Option<String>,
}

fn case(name: &'static str, message: impl Into<Message>, role: Role) -> Case {
    Case {
        name,
        message: message.into(),
        role,
        refs: Vec::new(),
        raw: None,
    }
}

fn offer_with(options: Vec<OfferOption>) -> FlexOffer {
    let mut o = flex_offer();
    o.options = options;
    o
}

fn opt(reference: &str, price: &str, power: i64) -> OfferOption {
    OfferOption {
        option_reference: reference.into(),
        price: price.parse().unwrap(),
        min_activation_factor: "0.5".parse().unwrap(),
        isps: vec![PowerIsp {
            span: span(69, 8),
            power,
        }],
    }
}

fn order_of(offer: &FlexOffer, option: &str) -> FlexOrder {
    let o = offer.option(Some(option)).unwrap();
    let mut order = flex_order();
    order.option_reference = Some(option.into());
    order.price = o.price;
    order.isps.clone_from(&o.isps);
    order
}

#[allow(clippy::too_many_lines)] // one case per rule, read top to bottom
fn rule_cases() -> Vec<Case> {
    use Role::{Agr, Dso};
    let mut cases: Vec<Case> = all_messages()
        .into_iter()
        .map(|(m, role)| Case {
            name: m.type_name(),
            message: m,
            role,
            refs: Vec::new(),
            raw: None,
        })
        .collect();

    // Cases uftp refuses cannot be sealed by uftp (encode validates), so they patch a valid
    // encoding.
    let patch = |name, m: Message, role, pairs: &[(&str, &str)]| {
        let mut xml = m.encode().unwrap();
        for (from, to) in pairs {
            assert!(xml.contains(from), "{name}: {from}");
            xml = xml.replacen(from, to, 1);
        }
        Case {
            raw: Some(xml),
            ..case(name, m, role)
        }
    };
    let req = || Message::from(flex_request());
    cases.push(patch(
        "isp-conflict",
        req(),
        Dso,
        &[(r#"<ISP Disposition="Available""#, r#"<ISP Start="70" Duration="1" MinPower="0" MaxPower="0"/><ISP Disposition="Available""#)],
    ));
    cases.push(patch(
        "isps-out-of-bounds",
        req(),
        Dso,
        &[(r#"Start="69" Duration="8""#, r#"Start="200" Duration="1""#)],
    ));
    cases.push(patch(
        "lacking-requested-disposition",
        req(),
        Dso,
        &[(r#"Disposition="Requested""#, r#"Disposition="Available""#)],
    ));
    cases.push(patch(
        "requested-power-discrepancy",
        req(),
        Dso,
        &[(
            r#"MinPower="-500000" MaxPower="0""#,
            r#"MinPower="-10000" MaxPower="10000""#,
        )],
    ));
    cases.push(patch(
        "power-discrepancy",
        req(),
        Dso,
        &[(
            r#"MinPower="-100000" MaxPower="100000""#,
            r#"MinPower="1" MaxPower="0""#,
        )],
    ));
    cases.push(patch(
        "expiration-after-isps",
        req(),
        Dso,
        &[(
            r#"ExpirationDateTime="2026-11-30T18:00:00Z""#,
            r#"ExpirationDateTime="2026-12-01T18:15:01Z""#,
        )],
    ));
    cases.push(patch(
        "lacking-isps",
        d_prognosis().into(),
        Agr,
        &[(r#"Duration="100""#, r#"Duration="99""#)],
    ));
    let mut half = flex_request();
    half.header.isp_duration = IspDuration::from_minutes(30).unwrap();
    half.isps = vec![FlexRequestIsp::requested(span(35, 4), -1, 0)];
    half.expiration = "2026-12-01T12:00:00Z".parse().unwrap();
    cases.push(case("isp-duration-rejected", half, Dso));
    let mut london = flex_request();
    london.header.time_zone = "Europe/London".parse().unwrap();
    cases.push(case("time-zone-rejected", london, Dso));

    let mut untouched = flex_offer();
    untouched.options[0].isps[0].span = span(77, 1);
    cases.push(case("request-mismatch", untouched, Agr));
    let base = offer_with(vec![opt("A", "100.00", -500_000)]);
    let mut spans = order_of(&base, "A");
    spans.isps[0].span = span(69, 4);
    let mut power = order_of(&base, "A");
    power.isps[0].power = -1;
    let mut price = order_of(&base, "A");
    price.price = "99.00".parse().unwrap();
    let mut factor = order_of(&base, "A");
    factor.activation_factor = "0.25".parse().unwrap();
    let mut currency = order_of(&base, "A");
    currency.currency = "USD".parse().unwrap();
    for (name, order) in [
        ("isp-mismatch", spans),
        ("power-mismatch", power),
        ("price-mismatch", price),
        ("activation-factor-below-min", factor),
        ("order-currency-mismatch", currency),
    ] {
        cases.push(Case {
            refs: vec![base.clone().into()],
            ..case(name, order, Dso)
        });
    }

    // SH-01: an order of option B on an offer whose options have different prices.
    let two = offer_with(vec![
        opt("A", "100.00", -500_000),
        opt("B", "200.00", -250_000),
    ]);
    cases.push(Case {
        refs: vec![two.clone().into()],
        ..case("sh01-order-two-priced-options", order_of(&two, "B"), Dso)
    });
    // SH-02: a price without the currency's two minor digits.
    cases.push(case(
        "sh02-price-scale",
        offer_with(vec![opt("A", "180", -500_000)]),
        Agr,
    ));
    // with the scale kept as written, the same offer at 180.00 passes Shapeshifter.
    cases.push(case(
        "sh02-price-two-digits",
        offer_with(vec![opt("A", "180.00", -500_000)]),
        Agr,
    ));
    // SH-03: an ISP without the optional Disposition attribute.
    let mut none = flex_request();
    none.isps[1].disposition = None;
    cases.push(case("sh03-isp-without-disposition", none, Dso));

    let settlement = || Message::from(flex_settlement());
    cases.push(patch(
        "settlement-period-outside",
        settlement(),
        Dso,
        &[(
            r#"<FlexOrderSettlement OrderReference="ORD-2026-0001" Period="2026-12-01""#,
            r#"<FlexOrderSettlement OrderReference="ORD-2026-0001" Period="2027-01-01""#,
        )],
    ));
    cases.push(patch(
        "settlement-period-backwards",
        settlement(),
        Dso,
        &[(r#"PeriodEnd="2026-12-31""#, r#"PeriodEnd="2026-10-31""#)],
    ));
    let agr = agr_portfolio_update();
    let agr_end = agr.connections[1].end_period.unwrap().to_string();
    cases.push(patch(
        "agr-connection-range-backwards",
        agr.into(),
        Agr,
        &[(
            &format!(r#"EndPeriod="{agr_end}""#),
            r#"EndPeriod="2020-01-01""#,
        )],
    ));
    let mut dso = dso_portfolio_update();
    dso.congestion_points[0].end_period = Some(date("2027-12-31"));
    dso.congestion_points[0].connections[0].end_period = Some(date("2027-06-30"));
    cases.push(patch(
        "dso-connection-outside-point",
        dso.into(),
        Dso,
        &[(r#"EndPeriod="2027-06-30""#, r#"EndPeriod="2028-06-30""#)],
    ));

    // The inner sender is not the wrapper's (Invalid Message).
    let foreign = Message::from(flex_request()).encode().unwrap().replace(
        r#"SenderDomain="dso.example""#,
        r#"SenderDomain="other.example""#,
    );
    cases.push(Case {
        raw: Some(foreign),
        ..case("sender-mismatch", flex_request(), Dso)
    });
    // A response to a request nobody sent.
    let mut orphan = flex_request();
    orphan.header.meta.message_id = MessageUuid::from_bytes([0xEE; 16]);
    let orphan = Message::from(orphan.reply(Reply::accepted(id(90), now())));
    cases.push(case("response-to-unknown-request", orphan, Agr));
    cases
}

/// What uftp says: `open`, the market of the stubs (PT15M, Europe/Amsterdam), and
/// `check_against` the referenced message where there is one.
fn uftp_verdict(doc: &str, refs: &[Message]) -> String {
    let refused = |e: &Rejection| {
        format!(
            "reject: {}",
            e.reason()
                .map_or_else(|| format!("{:?}", e.kind()), ToString::to_string)
        )
    };
    let opened = match open(doc.as_bytes(), &OpenOptions::default(), lookup) {
        Ok(o) => o,
        Err(e) => return refused(&e),
    };
    let market = Market {
        isp_duration: IspDuration::PT15M,
        time_zone: "Europe/Amsterdam".parse().unwrap(),
    };
    if let Err(e) = market.check(opened.message()) {
        return refused(&e);
    }
    let store: Vec<Message> = refs
        .iter()
        .cloned()
        .chain(all_messages().into_iter().map(|(m, _)| m))
        .collect();
    // the requests of the store, as sent; a response must answer one of them.
    let mut outbox = Outbox::new(uftp::jiff::SignedDuration::from_hours(24));
    for m in &store {
        outbox.record(m, now());
    }
    if let Err(e) = outbox.check(&opened, now()) {
        return refused(&e);
    }
    let find = |id: MessageUuid| {
        store
            .iter()
            .find(|m| m.meta().message_id == id && !m.is_response())
    };
    let checked = match opened.message() {
        Message::FlexOffer(o) => match o.flex_request_message_id.and_then(find) {
            Some(Message::FlexRequest(r)) => o.check_against(r),
            _ => Ok(()),
        },
        Message::FlexOrder(o) => match o.flex_offer_message_id.and_then(find) {
            Some(Message::FlexOffer(r)) => o.check_against(r),
            _ => Ok(()),
        },
        Message::FlexOfferRevocation(o) => match find(o.flex_offer_message_id) {
            Some(Message::FlexOffer(r)) => o.check_against(r),
            _ => Ok(()),
        },
        _ => Ok(()),
    };
    match checked {
        Ok(()) => "ok".into(),
        Err(e) => refused(&e),
    }
}

#[test]
#[ignore = "writes the rule cases; see interop/README.md"]
fn write_rules() {
    let root = work().join("rules");
    let _ = std::fs::remove_dir_all(&root);
    for (i, c) in rule_cases().into_iter().enumerate() {
        let dir = root.join(format!("{:02}-{}", i + 1, c.name));
        std::fs::create_dir_all(dir.join("refs")).unwrap();
        let domain = c.message.meta().sender_domain.to_string();
        let doc = match &c.raw {
            Some(inner) => seal_raw(inner, &domain, &c.role.to_string()),
            None => seal(&c.message, c.role, &key_for(c.role)).unwrap().to_xml(),
        };
        for (j, r) in c.refs.iter().enumerate() {
            std::fs::write(
                dir.join("refs").join(format!("{j}.xml")),
                r.encode().unwrap(),
            )
            .unwrap();
        }
        std::fs::write(dir.join("uftp.txt"), uftp_verdict(&doc, &c.refs)).unwrap();
        std::fs::write(dir.join("message.xml"), doc).unwrap();
    }
}

/// Shapeshifter's reason text → uftp's, where both mean the same refusal. Where its text
/// differs from the specification's label, that is SH-06.
const REASON_MAP: &[(&str, &str)] = &[
    ("Overlapping ISPs conflict", "ISP conflict"),
    ("ISPs out of bounds", "ISPs out of bounds"),
    (
        "Lacking Requested disposition",
        "Lacking Requested Disposition",
    ),
    (
        "One or more ISPs with a 'Requested' disposition has no direction",
        "Requested Power discrepancy",
    ),
    (
        "ExpirationDateTime out of bounds (ISPs related)",
        "ExpirationDateTime out of bounds",
    ),
    ("ISP duration rejected", "ISP duration rejected"),
    ("Time zone rejected", "Time zone rejected"),
    (
        "None of the ISPs with a 'requested' disposition in the referred FlexRequest, is mentioned in the FlexOffer",
        "Request mismatch",
    ),
    (
        "Ordered flexibility does not match the offered flexibility",
        "ISP mismatch",
    ),
    (
        "Ordered flexibility does not match the offered flexibility",
        "Power mismatch",
    ),
    (
        "Price in the order does not match the price given in the offer",
        "Price mismatch",
    ),
    ("Period out of bounds", "Period out of bounds"),
    ("Invalid Sender (not matching envelope)", "Invalid Message"),
    // §3.5 asks for the reference field's name; Shapeshifter's text omits it (SH-06).
    (
        "Unknown reference Request message ID",
        "Unknown reference FlexRequestMessageID",
    ),
];

/// Cases where the two judge differently, with Shapeshifter's verdict (a needle) and the
/// classification. None is ours.
const RULE_EXCEPTIONS: &[(&str, &str, &str)] = &[
    (
        "AGRPortfolioUpdateResponse",
        "Cannot determine recipient role for USEFRoleType CRO",
        "theirs SH-07",
    ),
    (
        "AGRPortfolioQueryResponse",
        "Cannot determine recipient role for USEFRoleType CRO",
        "theirs SH-07",
    ),
    (
        "DSOPortfolioUpdateResponse",
        "Cannot determine recipient role for USEFRoleType CRO",
        "theirs SH-07",
    ),
    (
        "DSOPortfolioQueryResponse",
        "Cannot determine recipient role for USEFRoleType CRO",
        "theirs SH-07",
    ),
    (
        "MeteringResponse",
        "Unknown reference Request message ID",
        "theirs SS-21: its XSD refuses the Metering it answers",
    ),
    ("Metering", "[Ee][0-9]{16}", "theirs SS-21"),
    (
        "FlexOffer",
        "Price in FlexOffer option is not valid for the given currency",
        "theirs SH-02: 125.5 EUR",
    ),
    (
        "FlexOfferRevocation",
        "this.uftpMessageSupport\" is null",
        "theirs SH-09",
    ),
    (
        "FlexSettlementResponse",
        "Unknown reference OrderReference",
        "theirs SH-10",
    ),
    (
        "power-discrepancy",
        "ok",
        "theirs SH-08: §3.8.2 Power discrepancy not checked",
    ),
    (
        "lacking-isps",
        "ok",
        "theirs SH-08: §3.8.1 Lacking ISPs not checked",
    ),
    (
        "activation-factor-below-min",
        "ok",
        "theirs SH-08: §4.2.24 ActivationFactor ≥ MinActivationFactor not checked",
    ),
    (
        "order-currency-mismatch",
        "ok",
        "theirs SH-08: an order in another currency than its offer",
    ),
    (
        "sh01-order-two-priced-options",
        "ISPs from the FlexOrder do not match",
        "theirs SH-01",
    ),
    (
        "sh02-price-scale",
        "Price in FlexOffer option is not valid for the given currency",
        "theirs SH-02",
    ),
    (
        "sh03-isp-without-disposition",
        "getDisposition()\" is null",
        "theirs SH-03",
    ),
];

#[test]
#[ignore = "reads the harness output; see interop/README.md"]
fn rules() {
    // rule-differential/SR-002: every validator ran, except the two that read the clock.
    let inventory =
        std::fs::read_to_string(work().join("validators.tsv")).expect("run interop/run.sh first");
    let excluded: Vec<&str> = inventory
        .lines()
        .filter(|l| l.contains("\texcluded: "))
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(
        excluded,
        [
            "ExpirationInTheFutureValidator",
            "PeriodFutureOrTodayValidator"
        ]
    );
    let ran = inventory.lines().filter(|l| l.ends_with("\trun")).count();
    assert_eq!(ran, 39, "validators run: {inventory}");

    // rule-differential/SR-001: compare both verdicts per case. A refusal uftp expects that
    // Shapeshifter accepts, unclassified, fails here.
    let verdicts = std::fs::read_to_string(work().join("rule-verdicts.tsv")).unwrap();
    let mut problems = Vec::new();
    let (mut agreed, mut classified) = (0, 0);
    for line in verdicts.lines() {
        let (dir, theirs) = line.split_once('\t').unwrap();
        let name = &dir[3..];
        let ours =
            std::fs::read_to_string(work().join("rules").join(dir).join("uftp.txt")).unwrap();
        if let Some(&(_, needle, _)) = RULE_EXCEPTIONS.iter().find(|e| e.0 == name) {
            if theirs.contains(needle) || (needle == "ok" && theirs == "ok") {
                classified += 1;
            } else {
                problems.push(format!(
                    "{dir}: classified, but Shapeshifter now says {theirs}"
                ));
            }
            continue;
        }
        let same = match (
            ours.strip_prefix("reject: "),
            theirs.strip_prefix("reject: "),
        ) {
            (None, None) => ours == "ok" && theirs == "ok",
            (Some(u), Some(s)) => REASON_MAP.iter().any(|&(st, ut)| st == s && ut == u),
            _ => false,
        };
        if same {
            agreed += 1;
        } else {
            problems.push(format!("{dir}: uftp {ours} / Shapeshifter {theirs}"));
        }
    }
    assert!(
        problems.is_empty(),
        "{agreed} agreed, {classified} classified; unexplained:\n{}",
        problems.join("\n")
    );
    assert_eq!(agreed + classified, rule_cases().len());
    // site/content/docs/interoperability.md states these numbers: update both together.
    assert_eq!((agreed, classified, rule_cases().len()), (35, 16, 51));
    assert_eq!(
        classified,
        RULE_EXCEPTIONS.len(),
        "every exception still occurs"
    );
}
