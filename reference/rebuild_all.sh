#!/usr/bin/env bash
# rebuild_all.sh [out-dir] - rebuild the coverage cases, accept them into the corpus, and
# regenerate the reference into out-dir (default: expected/). Use an out-dir such as
# /tmp/rxc-new to compare against expected/ before replacing it.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
"$HERE/make_cases.sh"
"$HERE/make_cases.sh" --accept
"$HERE/build_reference.sh" "${1:-$HERE/expected}"
