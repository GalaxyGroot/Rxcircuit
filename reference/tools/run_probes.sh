#!/usr/bin/env bash
# run_probes.sh <xcircuit-lib-dir> <fixture.ps> <out-dir>
# Runs every command's probes (tools/probes.tcl), one XCircuit process per command; after a
# crash, records it for that probe and restarts with the next one.
# Host: $XC_HOST if set, else <lib-dir>/xcircdnull, else tclsh8.6.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$(cd "${1:?lib dir}" && pwd)
FIX=${2:?fixture}
OUT=${3:?out dir}
if [ -n "${XC_HOST:-}" ]; then HOST=$XC_HOST
elif [ -x "$LIB/xcircdnull" ]; then HOST=$LIB/xcircdnull
else HOST=tclsh8.6; fi
TO=""; command -v timeout >/dev/null && TO="timeout ${XC_TIMEOUT:-60}"
mkdir -p "$OUT"; OUT=$(cd "$OUT" && pwd)
for cmd in $("$HOST" "$HERE/run_probe.tcl" list); do
  rm -f "$OUT/$cmd.tsv" "$OUT/.$cmd.cur" "$OUT/.$cmd.log"
  idx=0; crashes=0
  while :; do
    rc=0
    $TO "$HOST" "$HERE/run_probe.tcl" "$LIB" "$FIX" "$cmd" "$idx" "$OUT" \
      </dev/null >>"$OUT/.$cmd.log" 2>&1 || rc=$?
    [ "$rc" = 0 ] && break
    if [ -f "$OUT/.$cmd.cur" ]; then
      IFS=$'\t' read -r ci cid < "$OUT/.$cmd.cur"
      printf '%s\t%s\tcrash\texit %s\n' "$ci" "$cid" "$rc" >> "$OUT/$cmd.tsv"
      rm -f "$OUT/.$cmd.cur"
      idx=$((ci + 1)); crashes=$((crashes + 1))
    else
      printf -- '-\tstart\tcrash\texit %s (before the first probe)\n' "$rc" >> "$OUT/$cmd.tsv"
      break
    fi
    [ "$crashes" -gt 50 ] && break
  done
  n=$(wc -l < "$OUT/$cmd.tsv" 2>/dev/null || echo 0)
  printf '%-15s probes=%-3s errors=%-3s crashes=%s\n' "$cmd" "${n// /}" \
    "$(grep -c $'\terror\t' "$OUT/$cmd.tsv" 2>/dev/null || true)" "$crashes"
done
