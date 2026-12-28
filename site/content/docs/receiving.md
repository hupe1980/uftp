+++
title = "Receiving"
description = "How uftp verifies and checks a received UFTP message: two ways to say no, the Endpoint pipeline, HTTP, the outbox, retries and replays, trusted XML."
weight = 40
+++

## Two ways to say no

UFTP 3.1 (Appendix 4 §4) answers a refused message in one of two ways, and they are not
interchangeable:

| The document… | HTTP status | Then |
|---|---|---|
| is not acceptable XML, or too large | 400 | nothing |
| has a bad signature | 401 | nothing |
| lacks a Content-Length | 411 | nothing |
| comes from a sender whose key cannot be looked up | 419, retry later | nothing |
| comes from a sender over its quota | 429, with `Retry-After` | nothing |
| is valid and verified, but breaks a rule | **200** | a signed **Rejected** response, with the reason |

A receiver that answers a broken rule with 400 tells a compliant sender that its software is
broken. The sender then stops retrying a message it was owed a business answer for.

A `Rejection` knows which case it is. `http_status()` gives the status, and `response(id, now)`
gives the Rejected response when one is due. That response goes to the sender whose signature
verified, never to a domain the message merely names.

## The pipeline

`Endpoint::receive(document, now, lookup)` runs, in this order:

1. **open**: the wrapper, the key lookup, a strict Ed25519 check over exactly the received
   bytes, the schema, the binding of the inner sender to the wrapper's, the role allowed to
   send this type, the type's rules, and the recipient.
2. **replay**: a message older than a day, or one accepted before; see
   [Retries and replays](#retries-and-replays).
3. **market**, if set: the ISP duration and the time zone's UTC offsets.
4. **time**: a Flex message whose Period is over, and a request or offer that has expired.
5. **outbox**, if set: a response must answer a request this endpoint sent.

Only a message that passes every step is remembered. If a message is refused, say for its time
zone, its corrected resend with the same MessageID is judged afresh.

```rust
let mut endpoint = Endpoint::new(OpenOptions::for_recipient(me))
    .with_market(Market { isp_duration: IspDuration::PT15M, time_zone: "Europe/Amsterdam".parse()? })
    .with_outbox(Outbox::new(SignedDuration::from_hours(24)));
```

`Ok(opened)` means: act on this message, once.

Each step is also public on its own: `open`, `ReplayGuard::check`, `Market::check`,
`Message::check_time` and `Outbox::check`. Use them separately to build a pipeline of your own.

A CRO can also ask a portfolio update for `check_periods()`: no period ends before it starts,
and connections lie inside their congestion point's. The specification leaves the consequence
to the CRO (§3.6.1), so the pipeline does not refuse such an update.

## Over HTTP

With the `http` feature, a handler on the `http` 1.x types:

```rust
fn handle(endpoint: &mut Endpoint, request: http::Request<Bytes>) -> http::Response<String> {
    let outcome = endpoint.receive_request(&request, now, directory.lookup());
    match &outcome {
        // Message and receipt in one transaction; if it fails, the sender retries.
        Ok(opened) => if store(opened, opened.receipt()).is_err() {
            endpoint.forget(opened);
            return service_unavailable(); // your 503
        },
        Err(e) => if let Some(answer) = e.response(new_id(), now) { /* seal, then POST it later */ },
    }
    uftp::http::response(outcome.as_ref())
}
```

`receive_request` checks the headers before it reads the body:
- a missing Content-Length is 411;
- one that is over the limit, unparsable, given twice with different values, or not the
  body's real length is 400;
- a Content-Type other than `text/xml` in UTF-8 is 400.

`http::response` turns the outcome into the HTTP answer. A message that opened, or a broken
rule, gets 200 with an empty body. Anything else gets its status and one sentence as
`text/plain`, with `nosniff`. A 429 also carries `Retry-After`.

## The outbox

Without an outbox, any participant could send you an "acceptance" for a request you never
made. With one, every message you send is recorded:

```rust
endpoint.sent(&message, now);
```

A response is then accepted only if all of these hold:
- it answers a recorded request of the type it answers;
- it comes from the domain the request went to;
- it is addressed to the domain the request came from.

Anything else is *Unknown reference*, named after the response's reference attribute, for
example `FlexOfferMessageID`. `endpoint.outbox()?.request_for(&response)` finds the request.

## Retries and replays

A sender whose HTTP answer got lost sends the same message again, for at least an hour (App. 4
§3). The TimeStamp is signed, so every retry carries the original one. `ReplayGuard` tells the
cases apart by the message's content:

| The message | Refused as | Answer |
|---|---|---|
| has the id and content of an accepted one | *Already Submitted* | 200, no response: it counts as delivered |
| has the id of an accepted one, other content | *Duplicate Identifier* | 200, then a Rejected response |
| is stamped over 24 hours ago, or over 5 minutes ahead | too old, or the clocks differ | 200, then a Rejected response |
| comes from a sender with 100,000 remembered messages | over quota | 429 with `Retry-After` |

A copy is recognised even after the offer in it has expired, and when the sender signed it again
with a new key. Change the limits with a guard of your own:

```rust
let guard = ReplayGuard::new()
    .with_max_age(SignedDuration::from_hours(48))
    .with_capacity(10_000);
let endpoint = Endpoint::new(options).with_replay_guard(guard);
```

### When you do not keep a message

`receive` remembers a message before you have stored it. If storing fails, call
`endpoint.forget(&opened)` and answer 503: the retry is then accepted. Do the same when you
refuse a message for a reason of your own, so that its correction may reuse the MessageID.
Finish storing one message before you receive the next, or a copy arriving in between is
acknowledged too early.

### After a restart

The memory is in the process. Store each message's `opened.receipt()` (sender, id, TimeStamp,
SHA-256) with the message, and give those of the last 24 hours back:

```rust
let guard = ReplayGuard::new().with_receipts(stored_receipts);
```

Without them, a message accepted before the restart is accepted again. Rebuild the outbox the
same way, with `endpoint.sent(&message, sent_at)` for each stored request.

A FlexSettlement is answered after checking it against your orders; see
[Settling](@/docs/settling.md).

## Reading a message you already hold

An archived FlexOrder, a settlement another system verified, a test fixture: plain XML, no
envelope. Read it with the same limits, schema and rules:

```rust
let message = Message::decode_unverified(xml, DecodeOptions::default())?;
let order: FlexOrder = message.try_into()?;
```

Nothing is verified: no signature, sender, role or recipient. Bytes from a peer go through
`open` or the `Endpoint`, never through this. Without the `cs1` feature it is the only way
in, and needs no keys.
