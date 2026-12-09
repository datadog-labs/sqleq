#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_sqlwitness.sh SET: SQLWitness (refutes, never proves) on one set, on a private PostgreSQL 17,
# into $RUNS/SET/sqlwitness.jsonl (resumes). With a sample ($RUNS/SET/sample.txt), only its pairs.
#
#   sh run_sqlwitness.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
R=$RUNS/$SET; mkdir -p "$R"
s=$(date +%s)
"$SQLWITNESS_PY" -I "$BENCH/sqlwitness_run.py" "$SET" "$R/sqlwitness.jsonl" 2>>"$R/sqlwitness.log"
echo "sqlwitness $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$R/sqlwitness.jsonl") rows"
