//! The `http` feature: Appendix 4 on `http::Request` and `http::Response`.
#![cfg(feature = "http")]

mod common;

use ::http::header::{CONTENT_LENGTH, CONTENT_TYPE, HeaderValue};
use ::http::{HeaderMap, Method, Request, Response, StatusCode, Uri};
use common::*;
use uftp::transport::Delivery;
use uftp::*;

fn options() -> OpenOptions {
    OpenOptions::for_recipient(AGR.parse().unwrap())
}

fn uri() -> Uri {
    "https://agr.example/USEF/2019/SignedMessage"
        .parse()
        .unwrap()
}

fn sealed_request() -> Request<String> {
    let signed = seal(&flex_request().into(), Role::Dso, &dso_key()).unwrap();
    uftp::http::request(&uri(), &signed)
}

fn post(body: &str, content_length: Option<&str>) -> Request<String> {
    let mut r = Request::new(body.to_owned());
    *r.method_mut() = Method::POST;
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/xml; charset=utf-8"),
    );
    if let Some(l) = content_length {
        r.headers_mut()
            .insert(CONTENT_LENGTH, HeaderValue::from_str(l).unwrap());
    }
    r
}

fn length_of(body: &str) -> String {
    body.len().to_string()
}

fn status_of(r: &Response<String>) -> StatusCode {
    r.status()
}

#[test]
fn a_sealed_message_becomes_a_post() {
    let signed = seal(&flex_request().into(), Role::Dso, &dso_key()).unwrap();
    let r = uftp::http::request(&uri(), &signed);
    assert_eq!(r.method(), Method::POST);
    assert_eq!(r.uri(), &uri());
    assert_eq!(r.headers()[CONTENT_TYPE], "text/xml; charset=utf-8");
    assert_eq!(r.headers()[CONTENT_LENGTH], length_of(r.body()).as_str());
    assert_eq!(r.body(), &signed.to_xml());
}

#[test]
fn the_post_opens_and_is_answered_200_empty() {
    let r = sealed_request();
    let outcome = uftp::http::open_request(&r, &options(), lookup);
    let opened = outcome.as_ref().unwrap();
    assert_eq!(opened.message(), &Message::from(flex_request()));
    let answer = uftp::http::response(outcome.as_ref());
    assert_eq!(status_of(&answer), StatusCode::OK);
    assert_eq!(answer.body(), "");
    assert!(answer.headers().get(CONTENT_TYPE).is_none());
}

#[test]
fn missing_content_length_is_411_from_the_headers_alone() {
    // edges-and-ergonomics/SR-002
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/xml"));
    let e = uftp::http::check_headers(&headers, &Limits::default()).unwrap_err();
    assert_eq!(e.kind(), RejectKind::LengthRequired);
    assert_eq!(e.http_status(), 411);
}

#[test]
fn a_length_over_the_limit_is_400_from_the_headers_alone() {
    // edges-and-ergonomics/SR-002
    let limits = Limits::default();
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("text/xml"));
    let over = u64::try_from(limits.max_bytes()).unwrap() + 1;
    headers.insert(CONTENT_LENGTH, HeaderValue::from(over));
    let e = uftp::http::check_headers(&headers, &limits).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Limits);
    assert_eq!(e.http_status(), 400);
    headers.insert(CONTENT_LENGTH, HeaderValue::from(over - 1));
    uftp::http::check_headers(&headers, &limits).unwrap();
}

#[test]
fn a_body_longer_than_its_content_length_is_400_and_not_parsed() {
    // edges-and-ergonomics/SR-001
    let body = "<".repeat(5_000); // would be a schema error if it were parsed
    let e = uftp::http::open_request(&post(&body, Some("100")), &options(), lookup).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Header);
    assert_eq!(e.http_status(), 400);
    assert!(e.to_string().contains("5000 bytes"), "{e}");

    let shorter = sealed_request();
    let mut r = post(
        shorter.body(),
        Some(&(shorter.body().len() + 1).to_string()),
    );
    *r.uri_mut() = uri();
    let e = uftp::http::open_request(&r, &options(), lookup).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Header);
}

#[test]
fn disagreeing_or_unparsable_content_lengths_are_400() {
    // edges-and-ergonomics/SR-001
    let limits = Limits::default();
    let base = || {
        let mut h = HeaderMap::new();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("text/xml"));
        h
    };
    let mut two = base();
    two.append(CONTENT_LENGTH, HeaderValue::from_static("100"));
    two.append(CONTENT_LENGTH, HeaderValue::from_static("200"));
    let e = uftp::http::check_headers(&two, &limits).unwrap_err();
    assert_eq!((e.kind(), e.http_status()), (RejectKind::Header, 400));

    let mut list = base();
    list.insert(CONTENT_LENGTH, HeaderValue::from_static("100, 200"));
    assert_eq!(
        uftp::http::check_headers(&list, &limits)
            .unwrap_err()
            .kind(),
        RejectKind::Header
    );

    for bad in ["-1", "ten", "", "+5", "0x10"] {
        let mut h = base();
        h.insert(CONTENT_LENGTH, HeaderValue::from_str(bad).unwrap());
        let e = uftp::http::check_headers(&h, &limits).unwrap_err();
        assert_eq!(e.kind(), RejectKind::Header, "{bad:?}");
    }

    // Identical repetitions are one value (RFC 9110 §8.6).
    let mut same = base();
    same.append(CONTENT_LENGTH, HeaderValue::from_static("100"));
    same.append(CONTENT_LENGTH, HeaderValue::from_static("100, 100"));
    uftp::http::check_headers(&same, &limits).unwrap();
}

#[test]
fn a_rule_failure_is_answered_200_and_its_response_is_kept() {
    // edges-and-ergonomics/SR-004
    let inner = Message::from(flex_request()).encode().unwrap().replacen(
        r#"<ISP Disposition="Available""#,
        r#"<ISP Start="70" MinPower="0" MaxPower="0"/><ISP Disposition="Available""#,
        1,
    );
    let doc = seal_raw(&inner, DSO, "DSO");
    let mut r = post(&doc, Some(&length_of(&doc)));
    *r.uri_mut() = uri();
    let outcome = uftp::http::open_request(&r, &options(), lookup);
    let e = outcome.as_ref().unwrap_err();
    assert_eq!(e.disposition(), Disposition::Respond);
    let answer = uftp::http::response(outcome.as_ref());
    assert_eq!(status_of(&answer), StatusCode::OK);
    assert_eq!(answer.body(), "");
    let Some(Message::FlexRequestResponse(rr)) = e.response(id(90), now()) else {
        panic!("a Rejected FlexRequestResponse")
    };
    assert_eq!(rr.header().result(), AcceptedRejected::Rejected);
}

#[test]
fn a_transport_error_is_plain_text_and_not_sniffed() {
    // edges-and-ergonomics/SR-003
    let doc = sealed_request()
        .into_body()
        .replace("Body=\"", "Body=\"AAAA");
    let r = post(&doc, Some(&length_of(&doc)));
    let outcome = uftp::http::open_request(&r, &options(), lookup);
    let e = outcome.as_ref().unwrap_err();
    assert_eq!(e.http_status(), 401);
    let answer = uftp::http::response(outcome.as_ref());
    assert_eq!(status_of(&answer), StatusCode::UNAUTHORIZED);
    assert_eq!(answer.headers()[CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
    assert_eq!(answer.body(), &e.to_string());

    let mut markup = post("<x/>", Some("4"));
    markup
        .headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("<b>x</b>"));
    let outcome = uftp::http::open_request(&markup, &options(), lookup);
    let answer = uftp::http::response(outcome.as_ref());
    assert_eq!(status_of(&answer), StatusCode::BAD_REQUEST);
    assert_eq!(answer.headers()[CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(answer.body(), &outcome.unwrap_err().to_string());
}

#[test]
fn every_kind_is_answered_with_its_own_status() {
    // edges-and-ergonomics/SR-004
    let kinds = [
        RejectKind::Schema,
        RejectKind::Limits,
        RejectKind::Signature,
        RejectKind::KeyLookup,
        RejectKind::LengthRequired,
        RejectKind::Header,
        RejectKind::RateLimited,
        RejectKind::Rule,
    ];
    for kind in kinds {
        let e = Rejection::new(kind, "[test]", "A sentence.");
        let answer = uftp::http::response(Err(&e));
        assert_eq!(answer.status().as_u16(), kind.http_status(), "{kind:?}");
        if kind == RejectKind::Rule {
            assert_eq!(answer.body(), "", "{kind:?}");
            assert!(answer.headers().is_empty(), "{kind:?}");
        } else {
            assert_eq!(answer.body(), &e.to_string(), "{kind:?}");
            assert_eq!(answer.headers()[CONTENT_TYPE], "text/plain; charset=utf-8");
            assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
        }
    }
}

#[test]
fn received_statuses_are_classified() {
    let with = |s: u16| {
        let mut r = Response::new(());
        *r.status_mut() = StatusCode::from_u16(s).unwrap();
        uftp::http::delivery(&r)
    };
    assert_eq!(with(503), Delivery::Retry);
    assert_eq!(with(200), Delivery::Delivered);
    assert_eq!(with(401), Delivery::Failed);
    assert_eq!(with(419), Delivery::Retry);
}

#[test]
fn content_type_case_and_quoting_are_accepted() {
    // Edge case: `text/XML;Charset="UTF-8"`.
    let mut r = sealed_request();
    r.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static(r#"text/XML;Charset="UTF-8""#),
    );
    uftp::http::open_request(&r, &options(), lookup).unwrap();
}

#[test]
fn a_rate_limit_is_answered_with_retry_after() {
    use uftp::jiff::SignedDuration;
    let mut guard = ReplayGuard::new(SignedDuration::from_mins(15)).with_capacity(1);
    let first = uftp::http::open_request(&sealed_request(), &options(), lookup).unwrap();
    guard.check(&first, now()).unwrap();
    let mut other = flex_request();
    other.header.meta.message_id = id(77);
    let signed = seal(&other.into(), Role::Dso, &dso_key()).unwrap();
    let second =
        uftp::http::open_request(&uftp::http::request(&uri(), &signed), &options(), lookup)
            .unwrap();
    let later = now().checked_add(SignedDuration::from_secs(359)).unwrap();
    let e = guard.check(&second, later).unwrap_err();
    let answer = uftp::http::response(Err(&e));
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(
        answer.headers()["retry-after"],
        "541",
        "15 min − 5 min 59 s, rounded up"
    );
    let other = uftp::http::response(Err(&Rejection::new(
        RejectKind::RateLimited,
        "[policy]",
        "Slow down.",
    )));
    assert!(other.headers().get("retry-after").is_none());
}

// the endpoint behind an HTTP handler.
#[test]
fn an_endpoint_receives_a_request_in_one_call() {
    use uftp::jiff::SignedDuration;
    let mut endpoint = Endpoint::new(options(), SignedDuration::from_mins(15));
    let mut no_length = sealed_request();
    no_length.headers_mut().remove(CONTENT_LENGTH);
    let e = endpoint
        .receive_request(&no_length, now(), lookup)
        .unwrap_err();
    assert_eq!(e.http_status(), 411);
    let opened = endpoint
        .receive_request(&sealed_request(), now(), lookup)
        .unwrap();
    assert_eq!(opened.message(), &Message::from(flex_request()));
    let again = endpoint.receive_request(&sealed_request(), now(), lookup);
    assert_eq!(
        uftp::http::response(again.as_ref()).status(),
        StatusCode::OK,
        "Already Submitted is a rule: 200"
    );
}

#[test]
fn lowered_limits_bound_the_request_and_the_endpoint() {
    // decode-unverified/SR-004
    let request = sealed_request();
    let small = options().with_limits(Limits::default().with_max_bytes(request.body().len() - 1));
    let e = uftp::http::open_request(&request, &small, lookup).unwrap_err();
    assert_eq!(e.kind(), RejectKind::Limits, "{e}");
    let mut endpoint = Endpoint::new(small, uftp::jiff::SignedDuration::from_mins(5));
    let e = endpoint
        .receive_request(&request, now(), lookup)
        .unwrap_err();
    assert_eq!(e.kind(), RejectKind::Limits, "{e}");
    uftp::http::open_request(&request, &options(), lookup).unwrap();
}
