#!/bin/sh
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

# setup.sh: every tool of the comparison at its pin, under $TOOLS (default target/verieql-comparison/tools).
# Each step is skipped when its result is there, so run it again after a failure.
#
#   sh bench/verieql-comparison/setup.sh
#
# Needs: git, curl, unzip, cmake, a C++17 compiler and libclang (cvc5 and the z3 bindings), rustup
# (stable, plus the nightly QED pins below), a JDK 21 for QED's parser ($QED_JAVA_HOME, or JAVA_HOME),
# a JDK 17+ for SQLSolver, Maven, python3, bc. macOS arm64 or Linux x86_64.
# Written from the steps that built the original run's tools on macOS arm64; Linux URLs are untested.
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
mkdir -p "$TOOLS"
step() { echo "== $*"; }
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) PY_TRIPLE=aarch64-apple-darwin; Z3_OLD=arm64-osx-11.0; Z3_NEW=arm64-osx-15.7.3; CVC5_OLD=cvc5-macOS-arm64 ;;
  Linux-x86_64) PY_TRIPLE=x86_64-unknown-linux-gnu; Z3_OLD=x64-glibc-2.31; Z3_NEW=x64-glibc-2.39; CVC5_OLD=cvc5-Linux ;;
  *) echo "setup.sh knows macOS arm64 and Linux x86_64 only" >&2; exit 2 ;;
esac
fetch() { [ -s "$2" ] || { mkdir -p "$(dirname "$2")"; curl -sSfL -o "$2.part" "$1" && mv "$2.part" "$2"; }; }
clone() {  # clone URL DIR COMMIT: a new clone at COMMIT; a directory already there is left as it is
  if [ -e "$2" ]; then
    h=$(git -C "$2" rev-parse HEAD 2>/dev/null || echo "not a git checkout")
    case $h in "$3"*) ;; *) echo "   $2 is at $h, not $3: left as it is" ;; esac
    return 0
  fi
  rm -rf "$2.part"; git clone -q "$1" "$2.part" && git -C "$2.part" checkout -q "$3" && mv "$2.part" "$2"
}

# ---- sqleq (this checkout): cvc5 at its pin, then the binaries; build.rs downloads PostgreSQL 17.11
step "sqleq"
cd "$SQLEQ"
[ -x target/release/sqleq-cvc5 ] || sh tools/build_cvc5.sh          # cvc5 c445480c + sqleq-cvc5
cargo build --release --bin sqleq-frontend --bin sqleq-check            # default features: solver, fuzz
cargo build --release --no-default-features --features solver --bin sqleq-solver
cargo build --release --no-default-features --features duckdb --bin sqleq-fuzz
cd - >/dev/null

# ---- VeriEQL: Python 3.11 (its z3py files need z3-solver 4.12.1), the authors' patched z3 bindings
step "VeriEQL (CC BY-NC-SA 4.0, non-commercial use only: https://creativecommons.org/licenses/by-nc-sa/4.0/)"
clone https://github.com/VeriEQL/VeriEQL "$VERIEQL_DIR" "$VERIEQL_COMMIT"
python311() {  # $PYTHON, fetched into $TOOLS/python unless config.local.sh names one
  [ -x "$PYTHON" ] && return 0
  fetch "https://github.com/astral-sh/python-build-standalone/releases/download/20261026/cpython-3.11.18%2B20261026-$PY_TRIPLE-install_only.tar.gz" "$TOOLS/dl/python.tgz"
  tar -xzf "$TOOLS/dl/python.tgz" -C "$TOOLS"                          # -> $TOOLS/python
}
if [ ! -x "$VERIEQL_PY" ]; then
  python311
  V=$(dirname "$(dirname "$VERIEQL_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q -r "$BENCH/verieql-requirements.txt"
  "$V/bin/pip" install -q --no-deps z3-solver==4.12.1.0
  cp "$VERIEQL_DIR"/z3py_libs/*.py "$V"/lib/python3.11/site-packages/z3/
  (cd "$VERIEQL_DIR" && "$VERIEQL_PY" -m test.test_env)               # prints Equivalent / Non-Equivalent
fi

# ---- QED's solvers: z3 4.12.3 (what the authors' Nix "z3-4.12.2" prints) and cvc5 1.0.8, on PATH at run time
step "QED's z3 and cvc5"
Q=$TOOLS/qed-solvers   # the downloads; $QED_SOLVERS may name other directories, like a PATH
found() { (PATH=$QED_SOLVERS; command -v z3 && command -v cvc5) >/dev/null 2>&1; }
if ! found || { [ ! -x "$QED_PROVER" ] && [ ! -s "$Q/include/z3.h" ]; }; then
  fetch "https://github.com/Z3Prover/z3/releases/download/z3-4.12.3/z3-4.12.3-$Z3_OLD.zip" "$TOOLS/dl/z3-4.12.3.zip"
  rm -rf "$Q" && mkdir -p "$Q" && unzip -q "$TOOLS/dl/z3-4.12.3.zip" -d "$Q" && mv "$Q"/z3-4.12.3-*/* "$Q"/
  fetch "https://github.com/cvc5/cvc5/releases/download/cvc5-1.0.8/$CVC5_OLD" "$Q/bin/cvc5"
  chmod +x "$Q/bin/cvc5" "$Q/bin/z3"
fi

# ---- QED's prover: a nightly of its day (it uses unstable features), linked to that z3
step "QED prover"
QD=$(dirname "$(dirname "$(dirname "$QED_PROVER")")")
clone https://github.com/qed-solver/prover "$QD" 3b726208be843d59064c06d4c4353e783357dc33
if [ ! -x "$QED_PROVER" ]; then
  rustup toolchain install nightly-2026-11-24 --profile minimal
  (cd "$QD" && Z3_SYS_Z3_HEADER="$Q/include/z3.h" BINDGEN_EXTRA_CLANG_ARGS="-I$Q/include" \
     RUSTFLAGS="-L $Q/bin -C link-arg=-Wl,-rpath,$Q/bin" rustup run nightly-2026-11-24 cargo build --release)
fi

# ---- QED's parser (Calcite), on JDK 21: its pom asks for 19, and preview features need the JDK's own
step "QED parser"
PD=$(dirname "$(dirname "$QED_PARSER_JAR")")
clone https://github.com/qed-solver/parser "$PD" 684daf23e5c2595726d3411ff3dc04b1c38a4409
JH=${QED_JAVA_HOME:-${JAVA_HOME:-}}
if [ ! -s "$QED_PARSER_JAR" ]; then
  sed -i.orig 's|<source>19</source>|<source>21</source>|; s|<target>19</target>|<target>21</target>|' "$PD/pom.xml"
  (cd "$PD" && JAVA_HOME=$JH mvn -q -B -DskipTests package)
fi
mkdir -p "$QED_DRIVER"
[ -s "$QED_DRIVER/TimedParse.class" ] || \
  "${JH:+$JH/bin/}javac" --release 21 --enable-preview -cp "$QED_PARSER_JAR" -d "$QED_DRIVER" "$BENCH/TimedParse.java"

# ---- SQLSolver: the fork's main, plus a reader for sqleq's case files (patches/); z3 4.16.0
step "SQLSolver"
clone https://github.com/mudathirmahgoub/SQLSolver "$SQLSOLVER_DIR" dcc2a91
if [ ! -x "$SQLSOLVER_DIR/bin/sqleq-sqlsolver" ]; then
  git -C "$SQLSOLVER_DIR" -c user.name=setup -c user.email=setup@localhost am -q "$BENCH/patches/sqlsolver-sqleq-input.patch"
fi
ls "$SQLSOLVER_DIR"/build/libs/sqlsolver-*-all.jar >/dev/null 2>&1 || (cd "$SQLSOLVER_DIR" && ./gradlew -q fatJar)
if [ ! -s "$SQLSOLVER_Z3_JAR" ]; then
  fetch "https://github.com/Z3Prover/z3/releases/download/z3-4.16.0/z3-4.16.0-$Z3_NEW.zip" "$TOOLS/dl/z3-4.16.0.zip"
  Z=$(dirname "$SQLSOLVER_Z3_LIB")
  rm -rf "$Z" && mkdir -p "$Z" && unzip -q "$TOOLS/dl/z3-4.16.0.zip" -d "$Z" && mv "$Z"/z3-4.16.0-*/* "$Z"/
fi

# ---- Polygon: the authors' Zenodo artifact (CC BY 4.0; the GitHub repository has no licence), its
# unpinned requirements as of the artifact's day; z3-solver's own z3 binary is the one it runs
step "Polygon"
if [ ! -d "$POLYGON_DIR" ]; then
  fetch https://zenodo.org/api/records/15059866/files/polygon-artifact-evaluation.zip/content "$TOOLS/dl/polygon.zip"
  echo "8ad6a0961698a987cacfcd765e208c0ad7ec5302c35830e2098fe1c16bd834fe  $TOOLS/dl/polygon.zip" | shasum -a 256 -c -s
  mkdir -p "$(dirname "$POLYGON_DIR")" && unzip -q "$TOOLS/dl/polygon.zip" -d "$(dirname "$POLYGON_DIR")"
fi
if [ ! -x "$POLYGON_PY" ]; then
  python311; V=$(dirname "$(dirname "$POLYGON_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --upgrade pip
  "$V/bin/pip" install -q --uploaded-prior-to 2025-03-20T00:00:00Z -r "$POLYGON_DIR/requirements.txt"
fi

# ---- SQLWitness (Apache-2.0), with its PostgreSQL extra, at the versions this comparison ran
step "SQLWitness"
clone https://github.com/wanteatfruit/SQLWitness "$SQLWITNESS_DIR" bab13266a12694e890d9f85033a396b7d92641c4
if [ ! -x "$SQLWITNESS_PY" ]; then
  python311; V=$(dirname "$(dirname "$SQLWITNESS_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --upgrade pip
  "$V/bin/pip" install -q "$SQLWITNESS_DIR[postgres]" sqlglot==23.12.1 SQLAlchemy==2.0.58 pydantic==2.14.4 \
    lark==1.3.1 python-dateutil==2.9.0.post0 PyYAML==6.0.4 psycopg2-binary==2.9.13
fi

# ---- ParSEval (Apache-2.0): its uv.lock's runtime pins; the driver reads its src/ in place
step "ParSEval"
clone https://github.com/sfu-db/ParSEval "$PARSEVAL_DIR" 88cfe245bcf249a5b0df561a6b09c116ff2a2896
if [ ! -x "$PARSEVAL_PY" ]; then
  python311; V=$(dirname "$(dirname "$PARSEVAL_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --no-deps sqlglot==23.12.1 sqlalchemy==2.0.49 z3-solver==4.16.0.0 pymysql==1.2.0 \
    psycopg2-binary==2.9.13 typing-extensions==4.15.0
  [ "$(uname -s)" = Linux ] && "$V/bin/pip" install -q --no-deps greenlet==3.5.0
fi

# ---- SQLution (Apache-2.0): a reader for sqleq's case files (patches/), built with its Gradle wrapper;
# z3 4.15.4, the one it ships for Linux (lib/), downloaded for macOS
step "SQLution"
clone https://github.com/haoran-ding/SQLution "$SQLUTION_DIR" 504c0b8a951435c94512b0b7fc9e3547910c6743
if [ ! -x "$SQLUTION_DIR/sqlution/bin/sqleq-sqlution" ]; then
  git -C "$SQLUTION_DIR" apply "$BENCH/patches/sqlution-sqleq-input.patch"
  (cd "$SQLUTION_DIR/sqlution" && JAVA_HOME=${SQLUTION_JAVA_HOME:-${JAVA_HOME:-}} ./gradlew --no-daemon -q :api:sqleqLibs)
fi
if [ "$(uname -s)" = Darwin ] && [ ! -d "$SQLUTION_Z3_LIB" ]; then
  fetch https://github.com/Z3Prover/z3/releases/download/z3-4.15.4/z3-4.15.4-arm64-osx-13.7.6.zip "$TOOLS/dl/z3-4.15.4.zip"
  echo "8bb3439772cafd75240d61abf255e89122850bab93563d1283b048359ab4e88f  $TOOLS/dl/z3-4.15.4.zip" | shasum -a 256 -c -s
  Z=$(dirname "$SQLUTION_Z3_LIB")
  rm -rf "$Z" && mkdir -p "$Z" && unzip -q "$TOOLS/dl/z3-4.15.4.zip" -d "$Z" && mv "$Z"/z3-4.15.4-*/* "$Z"/
fi   # on Linux: SQLUTION_Z3_LIB=$SQLUTION_DIR/sqlution/lib (untested)

step "done; now: SAMPLE=2000 sh $BENCH/run.sh"
