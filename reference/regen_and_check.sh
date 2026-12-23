#!/usr/bin/env bash
# regen_and_check.sh - regenerate the C reference in Docker and check Rxcircuit against it.
#
#   reference/regen_and_check.sh            back up expected/, rebuild, compare, run P6-3 test
#   reference/regen_and_check.sh --no-test  skip the cargo test step
#
# Steps: 1. copy expected/ to expected.old/ (replacing an older backup)
#        2. rebuild_all.sh (Docker: C XCircuit with the batch color fix, coverage cases,
#           full reference including expected/scripts/)
#        3. list expected/scripts/ and the step results of each case
#        4. refcheck.py compare expected.old expected (summary)
#        5. cargo test -p rxc-cli --test scripts (P6-3 exact comparison)
# Delete expected.old/ when you are satisfied.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
RUN_TEST=1
[ "${1:-}" = "--no-test" ] && RUN_TEST=0

say() { printf '\n=== %s\n' "$*"; }

say "1/5 backup expected/ -> expected.old/"
rm -rf "$HERE/expected.old"
cp -R "$HERE/expected" "$HERE/expected.old"

say "2/5 rebuild the reference in Docker (this takes a while)"
"$HERE/rebuild_all.sh"

say "3/5 script reference (P6-3)"
if [ ! -d "$HERE/expected/scripts" ]; then
  echo "!! expected/scripts/ was not created; see the Docker output above"
  exit 1
fi
for d in "$HERE"/expected/scripts/*/; do
  c=$(basename "$d")
  if [ -f "$d/steps.tsv" ]; then
    ok=$(grep -c $'\tok\t' "$d/steps.tsv" || true)
    er=$(grep -c $'\terror\t' "$d/steps.tsv" || true)
    printf '  %-18s ok=%s error=%s\n' "$c" "$ok" "$er"
  else
    printf '  %-18s (no steps.tsv)\n' "$c"
  fi
done

say "4/5 changes against the old reference"
python3 -I "$HERE/tools/refcheck.py" compare "$HERE/expected.old" "$HERE/expected" | tail -25 || true

if [ "$RUN_TEST" = 1 ]; then
  say "5/5 Rxcircuit against the new script reference"
  export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
  (cd "$ROOT" && cargo test -q -p rxc-cli --test scripts -- --nocapture 2>&1 | tail -40) || true
fi

say "done - tell Claude the reference is regenerated (expected.old/ is the backup)"
