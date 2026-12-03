#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# verieql_run.sh SET: VeriEQL in its own timeout mode (bound 1, 2, ... until $T s) on one set.
# Writes $RUNS/SET/verieql.out (VeriEQL's result lines, plus wall and position) and
# $RUNS/SET/verieql.jsonl (one line per pair, joined to the case files). Resumes from verieql.out.part*.
# With a sample ($RUNS/SET/sample.positions), runs only those pairs, in the order drawn.
#
#   sh verieql_run.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
case $SET in
  calcite) VQ_FILE=$VERIEQL_DIR/benchmarks/calcite/calcite2.jsonlines ;;          # 397 pairs
  literature) VQ_FILE=$VERIEQL_DIR/benchmarks/literature/literature-rewrite.jsonlines ;;   # 64
  leetcode) VQ_FILE=$VERIEQL_DIR/benchmarks/leetcode/leetcode.jsonlines ;;        # 23,994
  *) VQ_FILE=$CASES_ROOT/$SET/$SET.out ;;   # SQLution's sets, as make_cases_sqlution.py writes them
esac
[ -s "$VQ_FILE" ] || { echo "verieql_run.sh: no $VQ_FILE" >&2; exit 2; }
R=$RUNS/$SET; mkdir -p "$R"
export VQ_FILE VQ_TIMEOUT=$T PYTHONDONTWRITEBYTECODE=1 TQDM_DISABLE=1
if [ -s "$R/sample.positions" ]; then export VQ_POSITIONS=$R/sample.positions; fi
rc=0
"$VERIEQL_PY" "$BENCH/verieql_run.py" "$J" "$R/verieql.out" fork 2>>"$R/verieql.log" || rc=$?
tail -1 "$R/verieql.log"
[ "$rc" = 0 ] || exit "$rc"
"$VERIEQL_PY" "$BENCH/verieql_normalize.py" "$R/verieql.out" "$CASES_ROOT/$SET/manifest.jsonl" "$R/verieql.jsonl"
