+++
title = "How it is tested"
description = "The checks behind uftp: independent voters for XML and signatures, property tests, fuzzing, refusal snapshots and the Shapeshifter differential."
weight = 120
+++

A test earns its place by failing on a plausible defect. Wherever an independent
implementation can vote, it does.

| Check | What it proves |
|---|---|
| **xmllint** against the pinned XSDs | Every encoded type is schema-valid by a validator that is not uftp |
| **libsodium vectors** | CS1 signing and verification match libsodium byte for byte |
| **Property tests** (proptest) | Every type round-trips, and arbitrary free text either encodes to parseable XML or is refused. No refusal has a line break or exceeds 512 bytes |
| **Fuzzing** (cargo-fuzz) | Arbitrary bytes, as a document, as signed inner XML or as plain XML, never panic. Every message that opens re-seals and re-opens equal; every message read encodes and reads back equal |
| **Refusal snapshot** (insta) | The text of one refusal per kind and per reason is pinned |
| **DST days** | 92-, 96- and 100-ISP days in real time zones |
| **Shapeshifter differential** | The reference library verifies, parses and re-signs every type, and its validators judge 51 rule cases (see [Interoperability](@/docs/interoperability.md)) |

```sh
cargo test --all-features                       # set UFTP_REQUIRE_XMLLINT=1 to fail without xmllint
cargo test --no-default-features                # the messages and rules without signing
cargo +nightly fuzz run decode -- -dict=fuzz/uftp.dict -max_total_time=60   # also open_signed, open_document
```
