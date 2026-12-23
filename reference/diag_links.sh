#!/usr/bin/env bash
# diag_links.sh - show page/symbol links after loading logic8.ps and case_hier.ps
HERE=$(cd "$(dirname "$0")" && pwd)
for f in examples/logic8.ps cases/case_hier.ps; do
  docker run --rm --platform "${XC_REF_PLATFORM:-linux/amd64}" -v "$HERE:/r" xcircuit-ref \
    /opt/xcircuit/xcircdnull /r/tools/diag_links.tcl /opt/xcircuit "/r/corpus/$f" 2>&1 \
    | grep -E "^=====|^page |^library |Unattached"
done
