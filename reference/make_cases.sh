#!/usr/bin/env bash
# make_cases.sh - build the P0-5 coverage drawings with the C XCircuit (Docker).
#   Rxcircuit/reference/make_cases.sh            build all cases into reference/cases_out/
#   Rxcircuit/reference/make_cases.sh --accept   copy reviewed cases_out/case_*.ps into
#                                                corpus/cases/ and rewrite MANIFEST.tsv
# After --accept, run build_reference.sh to regenerate expected/ with the new files.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
OUT=$HERE/cases_out
if [ "${1:-}" = "--accept" ]; then
  mkdir -p "$HERE/corpus/cases"
  n=0
  for f in "$OUT"/case_*.ps; do [ -e "$f" ] || continue; cp "$f" "$HERE/corpus/cases/"; n=$((n+1)); done
  echo "accepted $n case file(s) into corpus/cases/"
  python3 -I "$HERE/tools/refcheck.py" manifest "$HERE/corpus"
  exit 0
fi
PLAT=${XC_REF_PLATFORM:-linux/amd64}
rm -rf "$OUT"; mkdir -p "$OUT"
DOCKER_BUILDKIT=1 docker build --platform "$PLAT" -f "$HERE/docker/Dockerfile" -t xcircuit-ref "$ROOT"
docker run --rm --platform "$PLAT" -v "$OUT:/out" xcircuit-ref bash -c '
  for c in $(/opt/xcircuit/xcircdnull /ref/tools/make_cases.tcl list); do
    rc=0; timeout 60 /opt/xcircuit/xcircdnull /ref/tools/make_cases.tcl /opt/xcircuit "$c" /out \
      </dev/null >"/out/case_$c.log" 2>&1 || rc=$?
    errs=$(grep -c "	error	" "/out/case_$c.steps.tsv" 2>/dev/null || true)
    printf "%-10s exit=%-3s errors=%-3s file=%s\n" "$c" "$rc" "$errs" "$( [ -f /out/case_$c.ps ] && echo yes || echo NO)"
  done'
echo "cases written to $OUT  (review the *.steps.tsv, then: $0 --accept)"
