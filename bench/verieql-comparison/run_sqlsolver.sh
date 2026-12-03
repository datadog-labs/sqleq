#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# run_sqlsolver.sh SET: SQLSolver (Java, its own Calcite front end) on one set, into
# $RUNS/SET/sqlsolver_original.csv (name,truth,verdict,bucket,ms,note). Skipped if the file is there.
# One JVM per pair; the wrapper kills a pair at T + 20 s (SQLSolver's own limit is soft).
#
#   sh run_sqlsolver.sh literature
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
SET=$1
C=${CASES:-$CASES_ROOT/$SET/cases}
OUT=$RUNS/$SET/sqlsolver_original.csv
mkdir -p "$RUNS/$SET"
[ -s "$OUT" ] && { echo "sqlsolver_original $SET: $OUT is there"; exit 0; }
[ -n "${SQLSOLVER_JAVA_HOME:-}" ] && export JAVA_HOME=$SQLSOLVER_JAVA_HOME
export SQLSOLVER_Z3_LIB SQLSOLVER_Z3_JAR
s=$(date +%s)
"$SQLSOLVER_DIR/bin/sqleq-sqlsolver" --timeout="$T" --jobs="$J" --out="$OUT.part" "$C" > "$RUNS/$SET/sqlsolver_original.log" 2>&1
mv "$OUT.part" "$OUT"
echo "sqlsolver_original $SET done in $(( $(date +%s) - s ))s"
