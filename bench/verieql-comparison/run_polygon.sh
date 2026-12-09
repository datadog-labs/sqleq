#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_polygon.sh SET: Polygon (refutes, never proves: no counterexample up to a fixed bound) on one
# set, into $RUNS/SET/polygon.jsonl (resumes). With a sample ($RUNS/SET/sample.positions), only its pairs.
#
#   sh run_polygon.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
PATH=$(dirname "$POLYGON_PY"):$PATH   # Polygon runs `z3` from PATH: z3-solver's, as in its Docker image
export PATH
R=$RUNS/$SET; mkdir -p "$R"
s=$(date +%s)
"$POLYGON_PY" -I -X pycache_prefix="$TOOLS/polygon-pycache" "$BENCH/polygon_run.py" "$SET" "$R/polygon.jsonl" \
  2>>"$R/polygon.log"
echo "polygon $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$R/polygon.jsonl") rows"
