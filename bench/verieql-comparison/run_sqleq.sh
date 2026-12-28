#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_sqleq.sh SET AXIS: one sqleq solver on one set, into $RUNS/SET/AXIS.jsonl (resumes).
#   AXIS = sqleq-solver | qed | cvc5 | cvc5-bounded | fuzz
#   CASES=DIR overrides the set's cases (a sample's copy).
# A set that MySQL judges is read in MySQL's spelling, DIR's sibling cases-mysql: its files say
# `-- dialect: mysql`, so sqleq reads the pair as MySQL does, and sqleq-fuzz runs it on MySQL.
#
#   sh run_sqleq.sh literature cvc5
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1 AXIS=$2
CASES=${CASES:-$CASES_ROOT/$SET/cases}
REND=$(rendering_of "$SET")
[ "$REND" = cases ] || CASES=$(dirname "$CASES")/$REND
if [ "$AXIS" = fuzz ] && [ "$(engine_of "$SET")" = mysql ] && [ -z "$SQLEQ_MYSQL_URL" ]; then
  echo "run_sqleq.sh: MySQL judges $SET: set SQLEQ_MYSQL_URL to a MySQL 8.4 server (config.sh)" >&2; exit 2
fi
R=$RUNS/$SET
mkdir -p "$R"
TT=$T
cvc5_budget() {
  awk "BEGIN { ms = int($T * 1000 + 0.5)
               if (ms < 900) b = ms + 100; else if (ms >= 4500) b = ms + 500; else b = 20 * int(ms / 18) + ms % 18
               print b / 1000 }"
}
case $AXIS in
  # sqleq-check sets cvc5's own limit two graces short of the budget, a grace being a twentieth of
  # the budget in whole milliseconds and between 0.05 and 0.25 s, and --cvc5-timeout would cap the
  # budget, graces included. So no cap: at the -t of cvc5_budget, cvc5's own limit is T, as every
  # other solver has, the driver ends a row cvc5 does not come back on a grace after it, and the
  # kill comes at that -t (T + 0.5 for a T of 4.5 s and more).
  cvc5) extra="--cvc5-bin $SQLEQ_BIN/sqleq-cvc5"; TT=$(cvc5_budget) ;;
  cvc5-bounded) extra="--cvc5-bin $SQLEQ_BIN/sqleq-cvc5 --cvc5-bound $CVC5_BOUND"; TT=$(cvc5_budget) ;;
  # sqleq-check runs one sqleq-solver driver unless told otherwise: with $J of them, this solver
  # works under the load every other one has, $J pairs at once
  sqleq-solver) extra="--sqleq-solver-bin $SQLEQ_BIN/sqleq-solver --sqleq-solver-jobs $J" ;;
  # the prover qed_original runs too ($QED_PROVER, which sqleq-check reads), with its z3 and cvc5
  qed) extra="--prover $QED_PROVER"; PATH=$QED_SOLVERS:$PATH; export PATH ;;
  fuzz) extra=""; TT=$FUZZ_T ;;   # the truth's counterexamples, not a solver in the tables
  *) echo "unknown axis $AXIS" >&2; exit 2 ;;
esac
s=$(date +%s)
"$SQLEQ_BIN/sqleq-check" --expect report-only --no-retry -q -t "$TT" -j "$J" --axes "frontend,$AXIS" \
  --bin-dir "$SQLEQ_BIN" $extra --jsonl "$R/$AXIS.jsonl" --resume "$CASES" > "$R/$AXIS.log" 2>&1 || true
echo "$AXIS $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$R/$AXIS.jsonl") rows"
