#!/usr/bin/env bash
# run_all.sh - run gen_reference.tcl on every corpus file, one XCircuit process per file.
#
#   run_all.sh <xcircuit-lib-dir> <out-dir> [corpus-dir]
#
# Host program: $XC_HOST if set, else <lib-dir>/xcircdnull if present, else tclsh8.6/tclsh.
# Each file gets <out-dir>/<group>/<file>/ with steps.tsv, info.txt, log.txt, exit.txt and
# whatever the steps wrote. A per-file time limit ($XC_TIMEOUT, default 60 s) stops hangs.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$(cd "${1:?xcircuit lib dir}" && pwd)
OUT=${2:?out dir}
CORPUS=${3:-$HERE/../corpus}
LIMIT=${XC_TIMEOUT:-60}

if [ -n "${XC_HOST:-}" ]; then HOST=$XC_HOST
elif [ -x "$LIB/xcircdnull" ]; then HOST=$LIB/xcircdnull
elif command -v tclsh8.6 >/dev/null; then HOST=tclsh8.6
else HOST=tclsh; fi
TO=""; command -v timeout >/dev/null && TO="timeout $LIMIT"

mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
echo "host: $HOST   lib: $LIB   out: $OUT"
pass=0; fail=0
while IFS= read -r f; do
  rel=${f#"$CORPUS"/}
  dest=$OUT/$rel
  rm -rf "$dest"; mkdir -p "$dest"
  rc=0
  $TO "$HOST" "$HERE/gen_reference.tcl" "$LIB" "$f" "$dest" </dev/null >"$dest/log.txt" 2>&1 || rc=$?
  echo "$rc" > "$dest/exit.txt"
  errs=$(grep -c $'\terror\t' "$dest/steps.tsv" 2>/dev/null || true)
  if [ "$rc" = 0 ]; then pass=$((pass+1)); else fail=$((fail+1)); fi
  printf '%-45s exit=%-3s step-errors=%s\n' "$rel" "$rc" "${errs:-?}"
done < <(find "$CORPUS" -type f \( -name '*.ps' -o -name '*.lps' \) | LC_ALL=C sort)
{
  echo "host=$HOST"
  "$HOST" <<<'puts [info patchlevel]' 2>/dev/null | sed 's/^/tcl=/' || true
  echo "date=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "files_exit0=$pass files_failed=$fail"
} > "$OUT/RUN.txt"
echo "done: $pass ran to the end, $fail failed (exit code != 0); see $OUT/RUN.txt"
