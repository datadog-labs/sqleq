#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SQLSolver (Ding et al., SIGMOD 2023) on the files the suite's export/to_sqlsolver.py writes.

    python3 -I drivers/sqlsolver.py IN.jsonl OUT.jsonl

An item is one pair of the exporter's files: its line of `sql1.sql` and of `sql2.sql`, and its
group's `schema.sql`. Each pair is SQLSolver's own command line, a JVM of the pair's own in a
session of its own:

    java ... sqlsolver.api.Entry -sql1=sql1.sql -sql2=sql2.sql -schema=schema.sql -output=result

started as ../../verieql-comparison's wrapper starts its JVM (the same jar, Z3 and options), with
SQLSolver's limit for a Z3 call at `T` (`-Dsqlsolver.z3.timeout`; the limit is soft, and a pair
makes more than one call), and killed at `T + grace`. `seconds` has the JVM's start in it.

    SQLSolver writes     the row
    EQ                   EQ
    NEQ                  UNKNOWN: SQLSolver's NEQ says it found no proof, and comes with no counterexample
    UNKNOWN              UNKNOWN: it gave up, or its parser or planner failed on the pair (its command
                         line answers UNKNOWN for both and prints no reason)
    TIMEOUT, or killed   TIMEOUT
    nothing              UNSUPPORTED when what it printed last is its parser's or its planner's word on
                         the pair (WHY_NOT below); else ERROR, with that line in `note`

`raw` is what SQLSolver wrote.
"""
import glob
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import rows   # noqa: E402

def command():
    """SQLSolver's JVM as ../../verieql-comparison's wrapper starts it (config.sh has the paths)."""
    e = os.environ
    home = e.get("SQLSOLVER_JAVA_HOME") or e.get("JAVA_HOME") or ""
    jars = sorted(glob.glob(os.path.join(e["SQLSOLVER_DIR"], "build", "libs", "sqlsolver-*-all.jar")))
    if not jars:
        sys.exit("sqlsolver.py: no fat jar under %s/build/libs" % e["SQLSOLVER_DIR"])
    return [os.path.join(home, "bin", "java") if home else "java",
            "-Djava.library.path=" + (e.get("SQLSOLVER_Z3_LIB") or os.path.join(e["SQLSOLVER_DIR"], "lib")),
            "-Dsqlsolver.z3.timeout=%d" % int(rows.T * 1000), "--enable-native-access=ALL-UNNAMED", "-Xss64m",
            "-cp", (e["SQLSOLVER_Z3_JAR"] + ":" if e.get("SQLSOLVER_Z3_JAR") else "") + jars[0], "sqlsolver.api.Entry"]


JVM = []   # command(), once main() has made it
# what the JVM prints last when it ends without an answer because it does not take the pair
WHY_NOT = re.compile(r"SqlParseException|ParseException|SqlValidatorException|CalciteContextException|"
                     r"UnsupportedOperationException|[Uu]nsupported|[Nn]ot supported|Encountered \"|Lexical error|"
                     r"Object '[^']*' not found|Column '[^']*' not found|No match found for function signature")


def read(answers, said, returncode):
    """(verdict, the row's other fields) of what SQLSolver wrote to its output file (`answers`,
    its lines) and printed (`said`, its lines) before it ended with `returncode`."""
    # the first line of what it printed that says why, else the last
    why = next((line for line in said if WHY_NOT.search(line)), said[-1] if said else "")
    if len(answers) != 1:
        head = "exit %s" % returncode if not answers else "%d answers for one pair" % len(answers)
        verdict = "UNSUPPORTED" if not answers and WHY_NOT.search(why) else "ERROR"
        return verdict, {"raw": None, "note": "%s: %s" % (head, why[:260]) if why else head}
    raw = answers[0]
    if raw == "EQ":
        return "EQ", {"raw": raw}
    if raw == "NEQ":
        return "UNKNOWN", {"raw": raw, "note": "SQLSolver's NEQ: no proof found, and no counterexample"}
    if raw == "UNKNOWN":   # also its answer for a pair its parser or planner fails on: it does not say which
        return "UNKNOWN", {"raw": raw, "note": why[:260] if WHY_NOT.search(why) else
                           "SQLSolver's UNKNOWN: it gave up, or does not take the pair; its command line does not say which"}
    if raw == "TIMEOUT":
        return "TIMEOUT", {"raw": raw}
    return "ERROR", {"raw": raw, "note": "an answer that is none of SQLSolver's four"}


def answer(item):
    work = tempfile.mkdtemp(prefix="sqlsolver-")
    try:
        for name, key in (("sql1.sql", "sql1"), ("sql2.sql", "sql2"), ("schema.sql", "schema")):
            with open(os.path.join(work, name), "w", encoding="utf-8") as f:
                f.write(item[key] + ("\n" if key != "schema" else ""))
        cmd = JVM + ["-sql1=" + os.path.join(work, "sql1.sql"), "-sql2=" + os.path.join(work, "sql2.sql"),
                     "-schema=" + os.path.join(work, "schema.sql"), "-output=" + os.path.join(work, "result")]
        t0 = time.time()
        with open(os.path.join(work, "log"), "w") as log:
            p = subprocess.Popen(cmd, cwd=work, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
            try:
                p.wait(timeout=rows.T + rows.GRACE)
                killed = False
            except subprocess.TimeoutExpired:
                killed = True
            seconds = time.time() - t0
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
            p.wait()
        if killed:
            return "TIMEOUT", seconds, {"raw": None, "note": "killed at %g s" % (rows.T + rows.GRACE)}
        with open(os.path.join(work, "log"), errors="replace") as f:
            said = [line.strip() for line in f if line.strip()]
        answers = []
        if os.path.exists(os.path.join(work, "result")):
            with open(os.path.join(work, "result")) as f:
                answers = [line.strip() for line in f if line.strip()]
        verdict, more = read(answers, said, p.returncode)
        return verdict, seconds, more
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    JVM[:] = command()
    rows.main(answer)
