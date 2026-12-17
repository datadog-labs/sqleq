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
SETS=${SETS:-literature calcite leetcode}   # VeriEQL's; SQLution's: spider sparksql sparksql_eq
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

# the engines that judge the answers (bench/compare): each set on the one suites.toml names, but
# for the sets named here. Spider is written for SQLite, and its case files are still written for
# PostgreSQL only, so PostgreSQL judges it until they are written for SQLite too.
COMPARE=${COMPARE:-$SQLEQ/bench/compare}
ENGINE_OVERRIDES=${ENGINE_OVERRIDES:-spider=postgres}
engine_of() { python3 -I "$BENCH/suite_engine.py" "$1"; }            # postgres | mysql | sqlite
rendering_of() { python3 -I "$BENCH/suite_engine.py" "$1" cases; }   # cases | cases-mysql
# MySQL 8.4, for the sets it judges (LeetCode): a server that is already up, as sqleq-fuzz's MySQL
# engine wants it (docs/fuzz.md). SQLEQ_MYSQL_URL=mysql://user:password@host:port names it for
# sqleq-fuzz and for the replay. Where no mysql client is on PATH, BENCH_MYSQL_CLIENT is the
# replay's client instead, as a whole command line (docker exec -i ... mysql -uroot).
SQLEQ_MYSQL_URL=${SQLEQ_MYSQL_URL:-}
BENCH_MYSQL_CLIENT=${BENCH_MYSQL_CLIENT:-}
# PostgreSQL 17: the one sqleq's build fetched, unless SQLEQ_PG_BIN (sqleq-fuzz's own variable) names
# another. The fetched one needs libxml2.so.2, which newer systems (Ubuntu 26.04) no longer have: there,
# install a PostgreSQL 17 and name its bin directory in config.local.sh.
SQLEQ_PG_BIN=${SQLEQ_PG_BIN:-}
PG_BIN=${PG_BIN:-${SQLEQ_PG_BIN:-$(ls -d "$SQLEQ_BIN"/postgresql/postgresql-17*/bin 2>/dev/null | head -1)}}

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

# a Python 3.11 for the tools' venvs (setup.sh fetches one)
PYTHON=${PYTHON:-$TOOLS/python/bin/python3}

# the tools with a runner of their own (run_TOOL.sh), each in a venv of its own
POLYGON_DIR=${POLYGON_DIR:-$TOOLS/polygon/polygon-artifact-evaluation}   # Zenodo 15059866, unpacked
POLYGON_PY=${POLYGON_PY:-$TOOLS/polygon-venv/bin/python}
SQLWITNESS_DIR=${SQLWITNESS_DIR:-$TOOLS/SQLWitness}
SQLWITNESS_PY=${SQLWITNESS_PY:-$TOOLS/sqlwitness-venv/bin/python}
PARSEVAL_DIR=${PARSEVAL_DIR:-$TOOLS/ParSEval}
PARSEVAL_PY=${PARSEVAL_PY:-$TOOLS/parseval-venv/bin/python}
SQLUTION_DIR=${SQLUTION_DIR:-$TOOLS/SQLution}                 # with patches/sqlution-sqleq-input.patch applied
SQLUTION_JAVA_HOME=${SQLUTION_JAVA_HOME:-${JAVA_HOME:-}}       # a JDK 17 to 21 (its Gradle 8.14 builds on no later)
# z3 4.15.4's libz3 and libz3java: SQLution ships them for Linux x86_64; setup.sh downloads macOS's
case "$(uname -s)" in
  Darwin) SQLUTION_Z3_LIB=${SQLUTION_Z3_LIB:-$TOOLS/z3-4.15.4/bin} ;;
  *) SQLUTION_Z3_LIB=${SQLUTION_Z3_LIB:-$SQLUTION_DIR/sqlution/lib} ;;
esac
SQLUTION_BOUND=${SQLUTION_BOUND:-$CVC5_BOUND}                 # the bound's cap, as cvc5-bounded's
# SQLution's JVM: its heap, and identity hash codes from a counter. At its pin SQLution adds a
# query's `x IS NOT NULL` conjuncts in the order a HashSet of Calcite identifiers iterates. Those
# have no hashCode of their own, so the order follows Object.hashCode(), and with it whether the
# pair's two plans are found identical (#446). With -XX:hashCode=3 a JVM hands the codes out from a
# counter, the same at every start. SQLution's main keeps that set in insertion order (ba2f99a):
# with a pin there, this option can go.
SQLUTION_JVM_OPTS=${SQLUTION_JVM_OPTS:-"-Xmx4g -XX:+UnlockExperimentalVMOptions -XX:hashCode=3"}

[ -n "$SQLEQ_MYSQL_URL" ] && export SQLEQ_MYSQL_URL
[ -n "$SQLEQ_PG_BIN" ] && export SQLEQ_PG_BIN
[ -n "$BENCH_MYSQL_CLIENT" ] && export BENCH_MYSQL_CLIENT
export SQLEQ WORK TOOLS T J SETS SAMPLE SEED CVC5_BOUND FUZZ_T CASES_ROOT RUNS DATA REPORT SQLEQ_BIN PG_BIN \
  COMPARE ENGINE_OVERRIDES \
  VERIEQL_COMMIT VERIEQL_DIR VERIEQL_PY QED_PROVER QED_PARSER_JAR QED_DRIVER QED_JAVA QED_SOLVERS \
  SQLSOLVER_DIR SQLSOLVER_JAVA_HOME SQLSOLVER_Z3_LIB SQLSOLVER_Z3_JAR \
  PYTHON POLYGON_DIR POLYGON_PY SQLWITNESS_DIR SQLWITNESS_PY PARSEVAL_DIR PARSEVAL_PY \
  SQLUTION_DIR SQLUTION_JAVA_HOME SQLUTION_Z3_LIB SQLUTION_BOUND SQLUTION_JVM_OPTS
