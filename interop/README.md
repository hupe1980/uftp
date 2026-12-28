# Shapeshifter conformance harness

A differential test of `uftp` against LF Energy's reference implementation,
`org.lfenergy.shapeshifter:shapeshifter-core` 4.0.0. It is dev-only: not part of the crate,
not published. CI runs it in the `interop` job.

```sh
UFTP_INTEROP_DIR=interop/work cargo test --test interop write -- --ignored  # uftp signs 26 types
interop/run.sh                                                              # Shapeshifter votes (Docker)
UFTP_INTEROP_DIR=interop/work cargo test --test interop -- --ignored --skip write  # uftp opens what it signed
```

For each message type, Shapeshifter verifies uftp's signature and parses the payload with
its own XSDs. It then re-serialises and re-signs the payload, and uftp must open the
result to the same message. A tampered copy of each document must fail verification.

Then Shapeshifter's validators vote:
- All 40 classes in `validation.base` and `validation.message` are built by reflection,
  with stubs for integrator state.
- Three are excluded because they read the system clock.
- They judge 51 rule cases: the 26 fixtures and one case per uftp rule.
- `tests/interop.rs::rules` compares each verdict with uftp's.

`tests/interop.rs` holds the expected verdicts. Every exception names its classification
(ours, theirs, the specification's) and its note on the
[interoperability page](https://hupe1980.github.io/uftp/docs/interoperability/).

The keys are the test suite's fixed seeds. Never put a real key in `interop/work/`.
