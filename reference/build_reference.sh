#!/usr/bin/env bash
# build_reference.sh - build the C XCircuit in Docker and write the reference outputs.
#   Rxcircuit/reference/build_reference.sh [out-dir]     (default: Rxcircuit/reference/expected)
# Pinned to linux/amd64 so references don't vary by host CPU (slower under emulation on
# Apple silicon). Override with XC_REF_PLATFORM=linux/arm64.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
OUT=${1:-$HERE/expected}
PLAT=${XC_REF_PLATFORM:-linux/amd64}
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
python3 -I "$HERE/tools/refcheck.py" verify "$HERE/corpus"
DOCKER_BUILDKIT=1 docker build --platform "$PLAT" -f "$HERE/docker/Dockerfile" -t xcircuit-ref "$ROOT"
docker run --rm --platform "$PLAT" -v "$OUT:/out" xcircuit-ref
echo "reference written to $OUT"
