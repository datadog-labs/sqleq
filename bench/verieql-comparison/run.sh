#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run.sh: the whole comparison, after setup.sh: VeriEQL's three sets, or SQLution's three when named.
# Every step resumes, so run it again after an interruption.
#
#   sh run.sh                          # 10 s a pair, 16 at once, all pairs (~14 h on 18 cores)
#   SAMPLE=2000 sh run.sh              # LeetCode on a random sample of 2,000 pairs (~1 h in all)
#   SETS=literature T=5 J=8 sh run.sh  # a quick look
#   SETS="spider sparksql sparksql_eq" sh run.sh   # SQLution's sets (~1 h), into the same WORK
#
# The page covers every set $WORK has results for, not only this run's $SETS.
#
# A work directory ($WORK) holds one LeetCode run, the full set or one sample: run.sh stops rather
# than mix them. For another sample, or the full set after a sample, use another WORK.
#
# Solvers run one at a time: every limit is wall clock, so two at once would cost each other answers.
#
# STEPS names the steps to run, all four by default: cases (the case files, and the sample), solvers
# (sqleq-fuzz and every solver), replay (the counterexamples on the set's engine), tables.
# run_slots.sh uses it: the solvers run there, a slot of cores each, and the rest here.
#   STEPS="replay tables" sh run.sh
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
stamp() { echo "$(date '+%H:%M:%S') $*"; }
NEW_TOOLS="polygon sqlution sqlwitness parseval"   # each with its run_TOOL.sh
mkdir -p "$RUNS" "$DATA"
STEPS=${STEPS:-cases solvers replay tables}
step() { case " $STEPS " in *" $1 "*) return 0 ;; esac; return 1; }
# more pairs at once than cores: a pair then takes longer than alone, and an answer past $T is a timeout
cores=$(case "$(uname -s)" in
  Darwin) sysctl -n hw.physicalcpu 2>/dev/null ;;
  *) lscpu -p=CORE,SOCKET 2>/dev/null | grep -v '^#' | sort -u | wc -l | tr -d ' ' ;;
esac) || cores=
case "$cores" in
  ''|0) ;;
  *) ! step solvers || [ "$J" -le "$cores" ] || echo "run.sh: J=$J pairs at once on $cores cores: answers will be lost to the load (README, Settings)" >&2 ;;
esac

# 1. the pairs as sqleq case files: VeriEQL's published ones (downloaded), SQLution's (from its
#    checkout); never committed
verieql_set() { case $1 in literature|calcite|leetcode) return 0 ;; *) return 1 ;; esac; }
if step cases; then for set in $SETS; do
  [ ! -s "$CASES_ROOT/$set/manifest.jsonl" ] || continue
  if ! verieql_set "$set"; then python3 -I "$BENCH/make_cases_sqlution.py" "$set"
  # with VeriEQL's checkout there, checked too: the pairs are the ones VeriEQL itself is run on
  elif [ -d "$VERIEQL_DIR/benchmarks" ]; then python3 -I "$BENCH/make_cases.py" "$set" --verieql "$VERIEQL_DIR"
  else python3 -I "$BENCH/make_cases.py" "$set"; fi
done; fi
# 2. the LeetCode sample, if asked for; never mixed with another sample or the full set
if step cases && echo " $SETS " | grep -q " leetcode "; then
  L=$RUNS/leetcode
  start_over="use another WORK, or delete $L to start over"
  want=${SAMPLE:+a sample of $SAMPLE (seed $SEED)}; want=${want:-the full set}
  if [ -s "$L/sample.positions" ]; then
    n=$(wc -l < "$L/sample.positions" | tr -d ' ')
    s=$(cat "$L/sample.seed" 2>/dev/null || echo "$SEED")
    if [ "$SAMPLE" != "$n" ] || [ "$SEED" != "$s" ]; then
      echo "run.sh: $WORK already holds a LeetCode sample of $n (seed $s), not $want; $start_over" >&2
      exit 2
    fi
  elif [ -n "$SAMPLE" ]; then
    for f in "$L"/*.jsonl "$L"/*.csv "$L"/verieql.out*; do
      if [ -e "$f" ]; then
        echo "run.sh: $WORK already holds LeetCode results of the full set, not $want; $start_over" >&2
        exit 2
      fi
    done
    python3 -I "$BENCH/make_sample.py" leetcode "$SAMPLE" "$SEED"
  fi
fi

for set in $SETS; do
  C=$CASES_ROOT/$set/cases
  unset REPLAY_CASES
  if [ -s "$RUNS/$set/sample.positions" ]; then
    C=$CASES_ROOT/$set-sample/cases; export REPLAY_CASES=$RUNS/$set/sample.txt
  fi
  export CASES=$C
  # the engine that judges the set, and the case files in its spelling
  E=$(engine_of "$set"); CE=$(dirname "$C")/$(rendering_of "$set")
  if step solvers; then
  # 3. the truth's counterexamples: sqleq-fuzz, on that engine
  stamp "fuzz $set"; sh "$BENCH/run_sqleq.sh" "$set" fuzz
  # 4. the solvers
  for ax in sqleq-solver qed cvc5 cvc5-bounded; do stamp "$ax $set"; sh "$BENCH/run_sqleq.sh" "$set" "$ax"; done
  stamp "sqlsolver_original $set"; sh "$BENCH/run_sqlsolver.sh" "$set"
  stamp "qed_original $set"; python3 -I "$BENCH/qed_original.py" "$set" "$T" "$J" > "$RUNS/$set/qed_original.log" 2>&1
  stamp "verieql $set"; sh "$BENCH/verieql_run.sh" "$set"
  for t in $NEW_TOOLS; do stamp "$t $set"; sh "$BENCH/run_$t.sh" "$set"; done
  fi
  step replay || continue
  stamp "replays $set"
  # 5. every counterexample replayed on the set's engine, under the pair's schema and constraints
  replay() {   # replay KIND SOURCE NAME: witnesses.py writes the rows, bench/compare replays them
    python3 -I "$BENCH/witnesses.py" "$set" "$1" "$2" "$RUNS/$set/witnesses-$3.jsonl"
    python3 -I "$COMPARE/validate.py" --engine "$E" --lexer "$E" --cases "$CE" -j "$J" \
      "$RUNS/$set/witnesses-$3.jsonl" "$RUNS/$set/replay-$3.jsonl"
  }
  P=$CASES_ROOT/$set/$set.out   # VeriEQL's published run, 600 s a pair (VeriEQL's sets only)
  replay verieql "$RUNS/$set/verieql.out" verieql
  if verieql_set "$set"; then replay verieql "$P" verieql-600; fi
  replay c "$RUNS/$set/cvc5.jsonl" cvc5
  replay b "$RUNS/$set/cvc5-bounded.jsonl" cvc5-bounded
  for t in $NEW_TOOLS; do replay tool "$RUNS/$set/$t.jsonl" "$t"; done
  # the pairs no replay can check: a query the engine rejects even on empty tables
  python3 -I "$COMPARE/engine_accepts.py" --engine "$E" --lexer "$E" --cases "$CE" -j "$J" \
    "$RUNS/$set/engine-accepts.jsonl"
done
unset CASES REPLAY_CASES

# 6. tables, cactus plots, the page: every set with results under $RUNS
step tables || exit 0
python3 -I "$BENCH/compare.py" "$T" > "$DATA/summary.txt"
python3 -I "$BENCH/gen_report.py"
cat "$DATA/summary.txt"
stamp "done: $REPORT/index.html"
