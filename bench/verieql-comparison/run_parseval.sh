#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_parseval.sh SET: ParSEval (sfu-db/ParSEval 88cfe24, its `disprove`) on one set, into
# $RUNS/SET/parseval.jsonl (resumes). It only refutes: a pair it finds no counterexample for is UNKNOWN.
# Queries run on a private PostgreSQL 17 ($PG_BIN), started and removed here. CASES=DIR overrides the cases.
#
#   sh run_parseval.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
mkdir -p "$RUNS/$SET"
s=$(date +%s)
"$PARSEVAL_PY" -I "$BENCH/parseval_run.py" "$SET" 2>>"$RUNS/$SET/parseval.log"
echo "parseval $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$RUNS/$SET/parseval.jsonl") rows"
