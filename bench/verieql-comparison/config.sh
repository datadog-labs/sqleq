# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# config.sh: every path and setting of the comparison, sourced by each script here.
# Each one can be set in the environment instead, or in config.local.sh next to this file.
#
#   BENCH=bench/verieql-comparison; . $BENCH/config.sh; echo $WORK
#
# Defaults are where setup.sh puts things: $WORK/tools/<tool>.

: "${BENCH:?set BENCH to this directory before sourcing config.sh}"
[ -f "$BENCH/config.local.sh" ] && . "$BENCH/config.local.sh"

SQLEQ=${SQLEQ:-$(cd "$BENCH/../.." && pwd)}            # this sqleq checkout
WORK=${WORK:-$SQLEQ/target/verieql-comparison}          # everything written goes under here
TOOLS=${TOOLS:-$WORK/tools}

# the experiment
T=${T:-10}                       # seconds per pair, every solver
J=${J:-16}                       # pairs at once
SETS=${SETS:-literature calcite leetcode}
SAMPLE=${SAMPLE:-}               # e.g. 2000: compare LeetCode on a random sample of that many pairs
SEED=${SEED:-20261124}
CVC5_BOUND=${CVC5_BOUND:-40}     # cvc5-bounded's cap; it steps 0, 1, 2, ... until the time is up
FUZZ_T=${FUZZ_T:-20}             # seconds per pair for sqleq-fuzz, the truth's counterexamples

# inputs and outputs
CASES_ROOT=${CASES_ROOT:-$WORK/verieql}   # SET/cases/**.sql, SET/manifest.jsonl, SET/SET.out
RUNS=${RUNS:-$WORK/runs}                  # SET/<solver>.jsonl|csv, replays
DATA=${DATA:-$WORK/data}                  # summary.json, cactus.json
REPORT=${REPORT:-$WORK/report}            # index.html, cactus.json

# sqleq (this checkout, built by setup.sh)
SQLEQ_BIN=${SQLEQ_BIN:-$SQLEQ/target/release}
PG_BIN=${PG_BIN:-$(ls -d "$SQLEQ_BIN"/postgresql/postgresql-17*/bin 2>/dev/null | head -1)}

# VeriEQL
VERIEQL_COMMIT=${VERIEQL_COMMIT:-493cbb81000205e33b0623cfd1c39106fa035fae}
VERIEQL_DIR=${VERIEQL_DIR:-$TOOLS/VeriEQL}
VERIEQL_PY=${VERIEQL_PY:-$TOOLS/verieql-venv/bin/python}

# QED: prover, its parser, and the solvers it calls
QED_PROVER=${QED_PROVER:-$TOOLS/qed/target/release/qed-prover}
QED_PARSER_JAR=${QED_PARSER_JAR:-$TOOLS/qed-parser/target/qed-parser-1.0-SNAPSHOT-jar-with-dependencies.jar}
QED_DRIVER=${QED_DRIVER:-$TOOLS/qed-driver}          # TimedParse.class
QED_JAVA=${QED_JAVA:-${QED_JAVA_HOME:+$QED_JAVA_HOME/bin/}java}   # a JDK 21 (the parser uses preview features)
QED_SOLVERS=${QED_SOLVERS:-$TOOLS/qed-solvers/bin}   # z3 4.12.3 and cvc5 1.0.8 (the authors' Nix build), first on PATH

# SQLSolver
SQLSOLVER_DIR=${SQLSOLVER_DIR:-$TOOLS/SQLSolver}     # with patches/sqlsolver-sqleq-input.patch applied
SQLSOLVER_JAVA_HOME=${SQLSOLVER_JAVA_HOME:-${JAVA_HOME:-}}   # a JDK 17 or later
SQLSOLVER_Z3_LIB=${SQLSOLVER_Z3_LIB:-$TOOLS/z3-4.16.0/bin}
SQLSOLVER_Z3_JAR=${SQLSOLVER_Z3_JAR:-$TOOLS/z3-4.16.0/bin/com.microsoft.z3.jar}

export SQLEQ WORK TOOLS T J SETS SAMPLE SEED CVC5_BOUND FUZZ_T CASES_ROOT RUNS DATA REPORT SQLEQ_BIN PG_BIN \
  VERIEQL_COMMIT VERIEQL_DIR VERIEQL_PY QED_PROVER QED_PARSER_JAR QED_DRIVER QED_JAVA QED_SOLVERS \
  SQLSOLVER_DIR SQLSOLVER_JAVA_HOME SQLSOLVER_Z3_LIB SQLSOLVER_Z3_JAR
