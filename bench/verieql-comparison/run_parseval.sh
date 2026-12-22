#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_parseval.sh SET: ParSEval (sfu-db/ParSEval v1.1.0, its `disprove`) on one set, into
# $RUNS/SET/parseval.jsonl (resumes). It only refutes: a pair it finds no counterexample for is UNKNOWN.
# Queries run on a private PostgreSQL 17 ($PG_BIN), started and removed here. CASES=DIR overrides the cases.
#
#   sh run_parseval.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
# setup.sh leaves a checkout and a venv that are already there as they are, so those of ParSEval
# v1.0.1, another program with other requirements, would be run here by a runner written for
# v1.1.0: both are refused.
PIN=$(sed -n 's/^COMMIT = "\([0-9a-f]*\)".*/\1/p' "$BENCH/parseval_run.py")
AT=$([ -e "$PARSEVAL_DIR/.git" ] && git -C "$PARSEVAL_DIR" rev-parse HEAD 2>/dev/null || true)
if [ -n "$AT" ] && [ "$AT" != "$PIN" ]; then
  echo "run_parseval.sh: $PARSEVAL_DIR is at $AT, not ParSEval's pin $PIN: move it and its venv away and run setup.sh again" >&2
  exit 1
fi
if ! "$PARSEVAL_PY" -I -c 'import psycopg, sqlglot, z3' 2>/dev/null; then
  echo "run_parseval.sh: $PARSEVAL_PY has not got ParSEval v1.1.0's requirements: move its venv away and run setup.sh again" >&2
  exit 1
fi
mkdir -p "$RUNS/$SET"
s=$(date +%s)
"$PARSEVAL_PY" -I "$BENCH/parseval_run.py" "$SET" 2>>"$RUNS/$SET/parseval.log"
echo "parseval $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$RUNS/$SET/parseval.jsonl") rows"
