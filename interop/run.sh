#!/usr/bin/env bash
# Runs the Shapeshifter conformance harness with Docker only (no local Java or Maven).
#   1. uftp writes its documents:   cargo test --test interop write -- --ignored
#   2. Shapeshifter votes:          interop/run.sh
#   3. uftp checks the result:      cargo test --test interop -- --ignored --skip write
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
test -d "$here/work/uftp" || { echo "run step 1 first: no $here/work/uftp" >&2; exit 1; }
docker run --rm \
  -v "$here":/interop -w /interop \
  -v uftp-interop-m2:/root/.m2 \
  maven:3.9-eclipse-temurin-21 \
  mvn -q -B compile exec:java
