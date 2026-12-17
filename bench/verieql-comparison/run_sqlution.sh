#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_sqlution.sh SET: SQLution (bounded verification, bound 1, 2, ... until $T s) on one set, into
# $RUNS/SET/sqlution.jsonl (resumes). $J workers, a JVM for each pair, from the checkout that
# patches/sqlution-sqleq-input.patch patched; a pair with no answer at T + 5 s is a TIMEOUT.
#
#   sh run_sqlution.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
# setup.sh leaves a checkout that is already there as it is, so one made before the pin moved would
# run another SQLution here: it is refused, as make_cases_sqlution.py refuses it, by the same pin.
PIN=$(sed -n 's/^COMMIT = "\(.*\)"$/\1/p' "$BENCH/make_cases_sqlution.py")
AT=$([ -e "$SQLUTION_DIR/.git" ] && git -C "$SQLUTION_DIR" rev-parse HEAD 2>/dev/null || true)
if [ -n "$AT" ] && [ "$AT" != "$PIN" ]; then
  echo "run_sqlution.sh: $SQLUTION_DIR is at $AT, not SQLution's pin $PIN: remove it and run setup.sh again" >&2
  exit 1
fi
if [ -n "$SQLUTION_JAVA_HOME" ]; then export JAVA_HOME=$SQLUTION_JAVA_HOME; fi
mkdir -p "$RUNS/$SET"
s=$(date +%s)
python3 -I "$BENCH/sqlution_run.py" "$SET" 2>> "$RUNS/$SET/sqlution.log"
echo "sqlution $SET done in $(( $(date +%s) - s ))s, $(wc -l < "$RUNS/$SET/sqlution.jsonl") rows"
