#!/usr/bin/env bash
# run_scripts.sh <lib-dir> <out-dir>: run every gen_scripts.tcl case in its own XCircuit.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$(cd "${1:?lib dir}" && pwd); OUT=${2:?out dir}
if [ -n "${XC_HOST:-}" ]; then HOST=$XC_HOST
elif [ -x "$LIB/xcircdnull" ]; then HOST=$LIB/xcircdnull
else HOST=tclsh; fi
# XC_HOST=/path/to/rxcircuit runs the Rust port (`rxcircuit run <script> ...`)
SUB=(); [ "$(basename "$HOST")" = rxcircuit ] && SUB=(run)
TO=""; command -v timeout >/dev/null && TO="timeout ${XC_TIMEOUT:-60}"
for c in sinusoid keybindings xcircuitrc_music pcbout; do
  d=$OUT/$c; rm -rf "$d"; mkdir -p "$d"; rc=0
  $TO "$HOST" ${SUB[@]+"${SUB[@]}"} "$HERE/gen_scripts.tcl" "$LIB" "$c" "$d" </dev/null >"$d/log.txt" 2>&1 || rc=$?
  echo "$rc" > "$d/exit.txt"
  printf 'script %-18s exit=%s errors=%s\n' "$c" "$rc" "$( [ -f "$d/steps.tsv" ] && grep -c $'\terror\t' "$d/steps.tsv" || { [ -f "$d/steps.tsv" ] || echo ?; } )"
done
