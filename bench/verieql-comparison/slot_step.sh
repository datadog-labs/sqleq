#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# slot_step.sh SLOT_DIR SET STEP: one slot's share of one step, one pair at a time, with the runner
# run.sh uses for it. run_slots.sh starts it inside the slot's cores and memory.
#
#   TOOLS=... CASES_ROOT=... SLOT_TMP=/tmp/b/s07 sh slot_step.sh PASS/s07 calcite cvc5
#
# The slot's slice is what slots.py wrote under SLOT_DIR: its case files, sample.positions and
# sample.txt. TOOLS and CASES_ROOT are shared by every slot and are not written to.
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd)
W=$1 SET=$2 STEP=$3
: "${TOOLS:?set TOOLS (shared by the slots)}" "${CASES_ROOT:?set CASES_ROOT (shared by the slots)}"
WORK=$W RUNS=$W/runs DATA=$W/data REPORT=$W/report CASES=$W/cases/$SET/cases J=1
# the runners start their own PostgreSQL servers on sockets under TMPDIR: short, and the slot's own
TMPDIR=${SLOT_TMP:?set SLOT_TMP (a short directory of this slot)}
export WORK RUNS DATA REPORT CASES J TOOLS CASES_ROOT TMPDIR
unset SAMPLE REPLAY_CASES
mkdir -p "$RUNS/$SET" "$TMPDIR"
. "$BENCH/config.sh"
# config.local.sh is read before the environment: a plain J=... in it would run many pairs at once here
[ "$J" = 1 ] || { echo "slot_step.sh: J is $J, not 1: config.local.sh sets it; write J=\${J:-N} there" >&2; exit 2; }
[ "$RUNS" = "$W/runs" ] || { echo "slot_step.sh: RUNS is $RUNS: config.local.sh sets it" >&2; exit 2; }
case $STEP in
  fuzz|sqleq-solver|qed|cvc5|cvc5-bounded) sh "$BENCH/run_sqleq.sh" "$SET" "$STEP" ;;
  sqlsolver_original) sh "$BENCH/run_sqlsolver.sh" "$SET" ;;
  qed_original) python3 -I "$BENCH/qed_original.py" "$SET" "$T" "$J" > "$RUNS/$SET/qed_original.log" 2>&1 ;;
  verieql) sh "$BENCH/verieql_run.sh" "$SET" ;;
  polygon|sqlution|sqlwitness|parseval) sh "$BENCH/run_$STEP.sh" "$SET" ;;
  *) echo "slot_step.sh: no step $STEP" >&2; exit 2 ;;
esac
