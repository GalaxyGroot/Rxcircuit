#!/usr/bin/env bash
# diag_hier.sh - netlist case_hier.ps top-first and subcircuit-first (tools/diag_hier_order.tcl)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
for o in top-first sub-first; do
  docker run --rm --platform "${XC_REF_PLATFORM:-linux/amd64}" -v "$HERE:/r" xcircuit-ref \
    /opt/xcircuit/xcircdnull /r/tools/diag_hier_order.tcl /opt/xcircuit /r/corpus/cases/case_hier.ps "$o" \
    2>&1 | grep -v "^Loaded\|^Created\|Unattached\|^Warning\|^$"
done
