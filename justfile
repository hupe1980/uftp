# uftp development tasks. Run `just` for the list; install just from https://just.systems.
# Each recipe runs what the matching CI job runs, so a green `just ci` means a green CI.

# Show the recipes.
default:
    @just --list

# Format the library and the fuzz crate.
fmt:
    cargo fmt --all
    cargo fmt --manifest-path fuzz/Cargo.toml

# Clippy pedantic, with and without the `http` feature.
lint:
    cargo clippy --all-targets -- -D warnings
    cargo clippy --all-targets --all-features -- -D warnings

# The test suite, with xmllint as the required XSD voter.
test:
    UFTP_REQUIRE_XMLLINT=1 cargo test --all-features

# Without signing: lint, test, http pulls cs1 back in, and no signing crate in the tree.
lean:
    cargo clippy --no-default-features --all-targets -- -D warnings
    UFTP_REQUIRE_XMLLINT=1 cargo test --no-default-features
    cargo check --no-default-features --features http
    ! cargo tree -e normal --no-default-features --prefix none | grep -E '^(ed25519-dalek|curve25519-dalek|sha2|base64|zeroize) v'

# The examples; the first must stay under 60 lines, and two keygen runs must differ.
examples:
    cargo run --example flex_request
    cargo run --example loopback
    test "$(cargo run -q --example keygen -- dso.example DSO)" != "$(cargo run -q --example keygen -- dso.example DSO)"
    test "$(wc -l < examples/flex_request.rs)" -lt 60

# API docs, as docs.rs builds them, with warnings as errors.
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features

# Everything the CI test job checks, except the slow parts below.
ci: lint test lean examples doc
    cargo fmt --all --check
    cargo deny --all-features check
    cargo deny --manifest-path fuzz/Cargo.toml check advisories
    cargo +1.88 check --all-features --locked

# Fuzz the three targets for SECONDS each (needs nightly and cargo-fuzz).
fuzz SECONDS="60":
    UFTP_WRITE_FUZZ_SEEDS=1 cargo test --test robustness write_fuzz_seeds -- --ignored
    cargo +nightly fuzz run open_signed -- -dict=fuzz/uftp.dict -max_total_time={{SECONDS}}
    cargo +nightly fuzz run open_document -- -dict=fuzz/uftp.dict -max_total_time={{SECONDS}}
    cargo +nightly fuzz run decode -- -dict=fuzz/uftp.dict -max_total_time={{SECONDS}}

# Mutation testing (slow): only for a stable version change such as 1.0, not while experimental.
mutants:
    cargo mutants --all-features

# The Shapeshifter differential (needs Docker): uftp writes, the Java library votes, uftp checks.
interop:
    UFTP_INTEROP_DIR=interop/work cargo test --test interop write -- --ignored
    interop/run.sh
    UFTP_INTEROP_DIR=interop/work cargo test --test interop -- --ignored --skip write

# Serve the documentation site on http://127.0.0.1:1111 with live reload.
site:
    zola --root site serve

# Check the site's internal links and build it into site/public.
site-build:
    zola --root site check --skip-external-links
    zola --root site build

# Remove build output, fuzz output and harness output.
clean:
    cargo clean
    rm -rf site/public interop/work interop/target fuzz/target fuzz/corpus fuzz/artifacts
