#!/usr/bin/env bash
# docker_run.sh - what the reference container runs (Dockerfile CMD): corpus outputs,
# Tcl API probes (P0-6), script outputs (P6-3), reference images (P0-7), C version.
set -u
LIB=/opt/xcircuit; OUT=/out; REF=/ref
"$REF/tools/run_all.sh" "$LIB" "$OUT" "$REF/corpus" || exit $?
"$REF/tools/run_probes.sh" "$LIB" "$REF/corpus/cases/case_hier.ps" "$OUT/api"
"$REF/tools/run_scripts.sh" "$LIB" "$OUT/scripts"
"$REF/tools/render_refs.sh" "$OUT"
cp "$LIB/C_VERSION" "$OUT/C_VERSION"
