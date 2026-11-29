# Changelog

All notable changes to this crate. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/), and before 1.0 a minor version may break the API.

## [0.2.0] - 2026-11-29

### Added

- The settle phase (§3.10.1). `FlexOrder::settlement`, `FlexOrderSettlement::{new,
  with_penalty}` and `FlexSettlement::new` build a settlement. `FlexSettlement::check_against`
  checks one against the accepted orders: *Missing Settlement Items*, or one Accepted or
  Disputed status per item, matched by OrderReference. `FlexOrderSettlement::{accept,
  dispute}` build a status directly.
- `OfferOption::new`.
- Documented signs for every settlement figure and the `i64` range of every power. Spec
  notes SS-23, SS-24 and SS-25.

### Changed

- MSRV 1.88 (was 1.96).
- The Shapeshifter differential runs against shapeshifter-core 3.7.0.

### Fixed

- A refusal could exceed 512 bytes when a quoted value was made of characters with long
  escapes. Quoted values are now also cut at 128 escaped bytes.

[0.2.0]: https://github.com/hupe1980/uftp/releases/tag/v0.2.0

## [0.1.0] - 2026-11-29

The first release: UFTP 3.1.0 in Rust.

### Added

- All 26 UFTP 3.1.0 messages with their XML codec, validated against the specification's
  XSDs, and the rules of §3.5 and the use cases (§3.6–§3.10) under the specification's 38
  rejection reasons.
- CS1 signing and strict verification (`seal`, `open`); `open` verifies before it parses.
- `Endpoint`: one receive call that checks, in order, the message, the market, the clock,
  the outbox and replays; refusals carry their HTTP status and, where due, the signed
  Rejected response.
- `ReplayGuard`, `Outbox`, `Market` and `Message::check_time` on their own.
- DST-correct ISP arithmetic (`IspSpan`, `DayGrid`).
- Constructors and flow helpers: `FlexRequest::offer`, `FlexOffer::order`, `check_against`.
- `Directory` with key rollover, and the DNS record names of Appendix 4.
- `transport` (content type, paths, delivery classification) and the optional `http`
  feature on the `http` 1.x types.
- Refusal texts that are safe to log: received text escaped, at most 512 bytes.

[0.1.0]: https://github.com/hupe1980/uftp/releases/tag/v0.1.0

## [0.0.0] - 2026-11-28

- Name reservation.
