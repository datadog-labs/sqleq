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
# a JDK 17+ for SQLSolver, Maven, python3 (3.11 or later). macOS arm64 or Linux x86_64. A MySQL 8.4
# server for the sets MySQL judges is not set up here: name one that is up in config.local.sh.
# Written from the steps that built the original run's tools on macOS arm64. On Linux x86_64 it has run
# as it stands on a clean Ubuntu 26.04, in an hour on 16 CPUs; what that machine needed first is in the
# README (On Linux).
set -eu
BENCH=$(cd "$(dirname "$0")" && pwd); . "$BENCH/config.sh"
mkdir -p "$TOOLS"
step() { echo "== $*"; }
# Each download's SHA-256, as GitHub served it on 2026-12-02 (its own digest, where it lists one, agrees)
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) PY_TRIPLE=aarch64-apple-darwin; Z3_OLD=arm64-osx-11.0; Z3_NEW=arm64-osx-15.7.3; CVC5_OLD=cvc5-macOS-arm64
    PY_SHA=cba3455e18516fbe8668cff2820c9b6a53447c552d612443c2b2fb60d390a908
    Z3_OLD_SHA=104a9ca7360b20d6fd5879a37c3e25de4dece5075037cc2948e42c20bffb0b40
    CVC5_OLD_SHA=afc82549d25a5e3807e47b7dd2ade57b549fa119cc5685140a8dc85ef3797077
    Z3_NEW_SHA=41828fa07d5cb77bfaee326e8e6dac074f26329c09c633f9e66012bb917cf8ae ;;
  Linux-x86_64) PY_TRIPLE=x86_64-unknown-linux-gnu; Z3_OLD=x64-glibc-2.31; Z3_NEW=x64-glibc-2.39; CVC5_OLD=cvc5-Linux
    PY_SHA=a87ee63646c8f8438b7af3954b2135ed2af91d033c631f12a8f20af903046d06
    Z3_OLD_SHA=be6e8231df29aca7dd79f8bd4c2db2f0b99675a91c2acef8b6b1c5a93e3b095a
    CVC5_OLD_SHA=fe74a3ae70462d715871918c6277c88b10a1335ab55ecfb53a10ff5aa501d20a
    Z3_NEW_SHA=7288c49a5bd6dbafd7b0b0d1f65956b91672da24b08f09242919af159be3418e ;;
  *) echo "setup.sh knows macOS arm64 and Linux x86_64 only" >&2; exit 2 ;;
esac
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
fetch() {  # fetch URL FILE SHA256: FILE, downloaded unless it is there with that SHA-256
  [ -s "$2" ] && [ "$(sha256 "$2")" = "$3" ] && return 0
  mkdir -p "$(dirname "$2")"
  curl -sSfL -o "$2.part" "$1"
  got=$(sha256 "$2.part")
  [ "$got" = "$3" ] || { echo "$1: SHA-256 $got, not $3" >&2; rm -f "$2.part"; exit 1; }
  mv "$2.part" "$2"
}
unpack_z3() {  # unpack_z3 ZIP DIR: the directory a z3 release zip holds, as DIR. A setting names DIR (config.sh), so
  # nothing that is there is removed: a DIR without the files setup looks for in it stops the run.
  if [ -e "$2" ]; then
    echo "setup.sh: $2 is there, but not the z3 files setup looks for in it: move it away, or name another directory" >&2
    exit 1
  fi
  rm -rf "$2.part" && mkdir -p "$2.part" && unzip -q "$1" -d "$2.part" && mv "$2.part"/z3-* "$2" && rmdir "$2.part"
}
clone() {  # clone URL DIR COMMIT [PATTERN...]: a new clone at COMMIT; a directory already there is left as it is.
  # With PATTERNs (git sparse-checkout's, not its cone mode) only that commit is fetched, and of it only the paths they keep
  if [ -e "$2" ]; then
    h=$(git -C "$2" rev-parse HEAD 2>/dev/null || echo "not a git checkout")
    case $h in "$3"*) ;; *) echo "   $2 is at $h, not $3: left as it is" ;; esac
    return 0
  fi
  url=$1; dir=$2; commit=$3; shift 3
  rm -rf "$dir.part"
  if [ $# -eq 0 ]; then
    git clone -q "$url" "$dir.part" && git -C "$dir.part" checkout -q "$commit" || return 1
  else
    git init -q "$dir.part" && git -C "$dir.part" remote add origin "$url" &&
      git -C "$dir.part" sparse-checkout set --no-cone "$@" &&
      git -C "$dir.part" fetch -q --depth 1 --filter=blob:none origin "$commit" &&
      git -C "$dir.part" checkout -q FETCH_HEAD || return 1
  fi
  mv "$dir.part" "$dir"
}

# ---- sqleq (this checkout): cvc5 at its pin, then the binaries; build.rs downloads PostgreSQL 17.11
step "sqleq"
cd "$SQLEQ"
sh tools/build_cvc5.sh    # cvc5 c445480c, built once; sqleq-cvc5 at this checkout, every time: a
                          # binary an older checkout built would answer for this one
cargo build --release --bin sqleq-frontend --bin sqleq-check            # default features: solver, fuzz
cargo build --release --no-default-features --features solver --bin sqleq-solver
# sqleq-fuzz with its MySQL and SQLite engines too. MySQL judges LeetCode, on a server SQLEQ_MYSQL_URL
# names (config.sh). SQLite is compiled into the binary (the feature needs Rust 1.89 or later):
# ../suite's sqleq rows read a pair written in SQLite, and a sqleq-fuzz without that engine answers
# `error` for every such pair
cargo build --release --no-default-features --features duckdb,mysql,sqlite --bin sqleq-fuzz
cd - >/dev/null

# ---- VeriEQL: Python 3.11 (its z3py files need z3-solver 4.12.1), the authors' patched z3 bindings
step "VeriEQL (CC BY-NC-SA 4.0, non-commercial use only: https://creativecommons.org/licenses/by-nc-sa/4.0/)"
clone https://github.com/VeriEQL/VeriEQL "$VERIEQL_DIR" "$VERIEQL_COMMIT"
python311() {  # $PYTHON, fetched into $TOOLS/python unless config.local.sh names one
  [ -x "$PYTHON" ] && return 0
  fetch "https://github.com/astral-sh/python-build-standalone/releases/download/20261026/cpython-3.11.18%2B20261026-$PY_TRIPLE-install_only.tar.gz" "$TOOLS/dl/python.tgz" "$PY_SHA"
  tar -xzf "$TOOLS/dl/python.tgz" -C "$TOOLS"                          # -> $TOOLS/python
}
if [ ! -x "$VERIEQL_PY" ]; then
  python311
  V=$(dirname "$(dirname "$VERIEQL_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --require-hashes --no-deps -r "$BENCH/verieql-requirements.txt"
  cp "$VERIEQL_DIR"/z3py_libs/*.py "$V"/lib/python3.11/site-packages/z3/
  (cd "$VERIEQL_DIR" && "$VERIEQL_PY" -m test.test_env)               # prints Equivalent / Non-Equivalent
fi

# ---- QED's solvers: z3 4.12.3 (what the authors' Nix "z3-4.12.2" prints) and cvc5 1.0.8, on PATH at run time
step "QED's z3 and cvc5"
Q=$TOOLS/qed-solvers   # the downloads; $QED_SOLVERS may name other directories, like a PATH
found() { (PATH=$QED_SOLVERS; command -v z3 && command -v cvc5) >/dev/null 2>&1; }
if ! found || { [ ! -x "$QED_PROVER" ] && [ ! -s "$Q/include/z3.h" ]; }; then
  fetch "https://github.com/Z3Prover/z3/releases/download/z3-4.12.3/z3-4.12.3-$Z3_OLD.zip" "$TOOLS/dl/z3-4.12.3.zip" "$Z3_OLD_SHA"
  rm -rf "$Q" && mkdir -p "$Q" && unzip -q "$TOOLS/dl/z3-4.12.3.zip" -d "$Q" && mv "$Q"/z3-4.12.3-*/* "$Q"/
  fetch "https://github.com/cvc5/cvc5/releases/download/cvc5-1.0.8/$CVC5_OLD" "$Q/bin/cvc5" "$CVC5_OLD_SHA"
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
clone https://github.com/mudathirmahgoub/SQLSolver "$SQLSOLVER_DIR" dcc2a91d8971a4c4d30b055f99d7d8428a1b754b
if [ ! -x "$SQLSOLVER_DIR/bin/sqleq-sqlsolver" ]; then
  git -C "$SQLSOLVER_DIR" -c user.name=setup -c user.email=setup@localhost am -q "$BENCH/patches/sqlsolver-sqleq-input.patch"
fi
ls "$SQLSOLVER_DIR"/build/libs/sqlsolver-*-all.jar >/dev/null 2>&1 || (cd "$SQLSOLVER_DIR" && ./gradlew -q fatJar)
if [ ! -s "$SQLSOLVER_Z3_JAR" ]; then
  fetch "https://github.com/Z3Prover/z3/releases/download/z3-4.16.0/z3-4.16.0-$Z3_NEW.zip" "$TOOLS/dl/z3-4.16.0.zip" "$Z3_NEW_SHA"
  unpack_z3 "$TOOLS/dl/z3-4.16.0.zip" "$(dirname "$SQLSOLVER_Z3_LIB")"
fi

# ---- Polygon: the authors' Zenodo artifact (CC BY 4.0; the GitHub repository has no licence), and
# what pip resolved its unpinned requirements to as of the artifact's day (polygon-requirements.txt);
# z3-solver's own z3 binary is the one it runs
step "Polygon"
if [ ! -d "$POLYGON_DIR" ]; then
  fetch https://zenodo.org/api/records/15059866/files/polygon-artifact-evaluation.zip/content "$TOOLS/dl/polygon.zip" \
    8ad6a0961698a987cacfcd765e208c0ad7ec5302c35830e2098fe1c16bd834fe
  mkdir -p "$(dirname "$POLYGON_DIR")" && unzip -q "$TOOLS/dl/polygon.zip" -d "$(dirname "$POLYGON_DIR")"
fi
if [ ! -x "$POLYGON_PY" ]; then
  python311; V=$(dirname "$(dirname "$POLYGON_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --require-hashes --no-deps -r "$BENCH/polygon-requirements.txt"
fi

# ---- SQLWitness (Apache-2.0): its dependencies, with its PostgreSQL extra and PyMySQL, at the versions
# this comparison ran (sqlwitness-requirements.txt); then the checkout itself, built with the venv's setuptools
step "SQLWitness"
clone https://github.com/wanteatfruit/SQLWitness "$SQLWITNESS_DIR" bab13266a12694e890d9f85033a396b7d92641c4
if [ ! -x "$SQLWITNESS_PY" ]; then
  python311; V=$(dirname "$(dirname "$SQLWITNESS_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --require-hashes --no-deps -r "$BENCH/sqlwitness-requirements.txt"
  "$V/bin/pip" install -q --no-deps --no-build-isolation "$SQLWITNESS_DIR"
fi

# ---- ParSEval v1.1.0 (no licence at this commit; v1.0.1 was Apache-2.0): its uv.lock's runtime pins
# (parseval-requirements.txt); the driver reads its src/ in place. The pin is parseval_run.py's COMMIT.
step "ParSEval"
clone https://github.com/sfu-db/ParSEval "$PARSEVAL_DIR" "$(sed -n 's/^COMMIT = "\([0-9a-f]*\)".*/\1/p' "$BENCH/parseval_run.py")"
if [ ! -x "$PARSEVAL_PY" ]; then
  python311; V=$(dirname "$(dirname "$PARSEVAL_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --require-hashes --no-deps -r "$BENCH/parseval-requirements.txt"
fi

# ---- SQLution (Apache-2.0): a reader for sqleq's case files (patches/), built with its Gradle wrapper;
# z3 4.15.4, the one it ships for Linux (lib/), downloaded for macOS
step "SQLution"
clone https://github.com/haoran-ding/SQLution "$SQLUTION_DIR" ba2f99af6ac974406c13539ba172791101d74fc7
if [ ! -x "$SQLUTION_DIR/sqlution/bin/sqleq-sqlution" ]; then
  git -C "$SQLUTION_DIR" apply "$BENCH/patches/sqlution-sqleq-input.patch"
  (cd "$SQLUTION_DIR/sqlution" && JAVA_HOME=${SQLUTION_JAVA_HOME:-${JAVA_HOME:-}} ./gradlew --no-daemon -q :api:sqleqLibs)
fi
if [ "$(uname -s)" = Darwin ] && [ ! -d "$SQLUTION_Z3_LIB" ]; then
  fetch https://github.com/Z3Prover/z3/releases/download/z3-4.15.4/z3-4.15.4-arm64-osx-13.7.6.zip "$TOOLS/dl/z3-4.15.4.zip" \
    8bb3439772cafd75240d61abf255e89122850bab93563d1283b048359ab4e88f
  unpack_z3 "$TOOLS/dl/z3-4.15.4.zip" "$(dirname "$SQLUTION_Z3_LIB")"
fi   # on Linux config.sh names the libz3 and libz3java that SQLution ships (sqlution/lib)

# ---- LASSO (Apache-2.0), run only from bench/suite/ (README, Installed, and run only from). Its pin without
# the 5 GB of published results and of other tools' copies it carries; what pip resolved its unpinned
# requirements.txt to as of the pin's day, with pymysql, which its execution tester needs for MySQL
# (lasso-requirements.txt); and PGlite, the PostgreSQL its tester runs queries on, at the versions npm
# resolved that day (lasso-pglite/): left to itself the tester installs it with npm on first use
step "LASSO"
clone https://github.com/xdata-lasso/lasso "$LASSO_DIR" 473ab8af6b808ecb238f29f1979e8a717eb3b697 \
  '/*' '!/polygon/' '!/web/' '!/results' '!/experiments/' '/experiments/*.py'
if [ ! -x "$LASSO_PY" ]; then
  python311; V=$(dirname "$(dirname "$LASSO_PY")")
  "$PYTHON" -m venv "$V"
  "$V/bin/pip" install -q --require-hashes --no-deps -r "$BENCH/lasso-requirements.txt"
fi
P=$LASSO_DIR/sql-execution-tester/.pglite_env    # where its tester looks for PGlite
if [ ! -d "$P/node_modules/@electric-sql/pglite" ]; then
  command -v npm >/dev/null 2>&1 || { echo "LASSO: PGlite needs Node.js 18 or later and npm" >&2; exit 1; }
  mkdir -p "$P" && cp "$BENCH/lasso-pglite/package.json" "$BENCH/lasso-pglite/package-lock.json" "$P/"
  (cd "$P" && npm ci --no-audit --no-fund --silent)
fi

# ---- SPES (Apache-2.0), run only from bench/suite/. Its pom.xml names no z3, so Maven gives the other
# libraries and javac compiles it against the Java bindings of z3 4.6.0, the release its README asks
# for: built for Linux x86_64, and for no arm64
step "SPES"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    clone https://github.com/georgia-tech-db/spes "$SPES_DIR" 8049f98d8e64a5c2c43d1ed581e7d5b6e0a006e2
    if [ ! -s "$SPES_Z3/com.microsoft.z3.jar" ]; then
      fetch https://github.com/Z3Prover/z3/releases/download/z3-4.6.0/z3-4.6.0-x64-ubuntu-16.04.zip "$TOOLS/dl/z3-4.6.0.zip" \
        3bdb9e4cefc91e3901aa860472a3a7de61aea6fab225d59dbf425dbba79c3908
      unpack_z3 "$TOOLS/dl/z3-4.6.0.zip" "$(dirname "$SPES_Z3")"
    fi
    if [ ! -s "$SPES_DIR/target/classpath.txt" ]; then
      JH=${SPES_JAVA_HOME:-}
      (cd "$SPES_DIR" && mkdir -p target/classes && find src -name '*.java' > target/sources.txt &&
        env ${JH:+"JAVA_HOME=$JH"} mvn -q dependency:build-classpath -Dmdep.outputFile=target/classpath.part &&
        "${JH:+$JH/bin/}javac" -nowarn --release 8 -cp "$(cat target/classpath.part):$SPES_Z3/com.microsoft.z3.jar" \
          -d target/classes @target/sources.txt && mv target/classpath.part target/classpath.txt)
    fi ;;
  *) echo "   left out: z3 4.6.0 has no build for this machine" ;;
esac

step "done; now: SAMPLE=2000 sh $BENCH/run.sh"
