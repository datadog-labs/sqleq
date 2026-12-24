#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SPES: its own test runner, `SimpleQueryTests.SimpleAnalysis`, on a file of one pair.

    python3 -I drivers/spes.py IN.jsonl OUT.jsonl

An item's `pair` is `{"name", "q1", "q2"}`, the pair as export/to_spes.py wrote it. SPES's
runner reads `testData/calcite_tests.json` below the directory it is started in and writes four
files there; so each pair gets a directory of its own with that file holding the one pair, and a
JVM of its own:

    java -Djava.library.path=$SPES_Z3 -cp $SPES_DIR/target/classes:<its libraries>:$SPES_Z3/com.microsoft.z3.jar \
        SimpleQueryTests.SimpleAnalysis

| the runner | verdict | `raw` |
|---|---|---|
| names the pair in `calciteProve.txt` | EQ | proved |
| names it in `cannotProve.txt` | UNKNOWN | not proved |
| names it in `cannotCompile.txt`, or prints `fail compile` | UNSUPPORTED | not compiled |
| names it nowhere: it passes over a query that has one of VALUE, EXISTS, ROW, ORDER, CAST, INTERSECT, EXCEPT, ` IN ` | UNSUPPORTED | passed over |
| names it in `bug.txt` (an exception while proving) | ERROR | bug |
| is still running at T + GRACE | TIMEOUT | killed |
| anything else | ERROR | no answer |

The runner has no time limit of its own, and its exit status says nothing: it ends in a division
by zero whenever one of its counts is zero, which with one pair is always. Because of that it
does not close `cannotCompile.txt`, and the reason a query did not compile is lost unless it was
long enough to be written before; `note` has it when it is there.

`seconds` is the JVM's whole run, its start included.
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rows   # noqa: E402

# what SimpleAnalysis.contains looks for in a query before it does anything with the pair
PASSED_OVER = ("VALUE", "EXISTS", "ROW", "ORDER", "CAST", "INTERSECT", "EXCEPT", " IN ")
FILES = (("calciteProve.txt", "proved"), ("cannotProve.txt", "not proved"), ("cannotCompile.txt", "not compiled"), ("bug.txt", "bug"))
VERDICT = {"proved": "EQ", "not proved": "UNKNOWN", "not compiled": "UNSUPPORTED", "passed over": "UNSUPPORTED", "bug": "ERROR"}


def stop(proc):
    """End a pair's process and all it started: its process group, and whatever else is in its
    session (a tool may give what it starts a group of its own)."""
    if proc.poll() is None:   # its number is its own until it has been waited for
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            pass
    for name in os.listdir("/proc"):
        if name.isdigit():
            try:
                with open(f"/proc/{name}/stat") as f:
                    fields = f.read().rpartition(")")[2].split()
                if int(fields[3]) == proc.pid:   # its session
                    os.kill(int(name), signal.SIGKILL)
            except (OSError, ValueError, IndexError):
                pass
    proc.wait()


def named(work, name):
    """{what SPES said of the pair: the lines it wrote after the pair's name} from its four files.
    A name's line stands alone."""
    got = {}
    for file, what in FILES:
        try:
            with open(os.path.join(work, file), encoding="utf-8", errors="replace") as f:
                lines = f.read().split("\n")
        except OSError:
            continue
        if name in lines:
            got[what] = lines[lines.index(name) + 1:]
    return got


def reason(lines):
    """The exception SPES wrote below a name: the first line that is not its rule of dashes."""
    return next((line.strip() for line in lines if line.strip() and not set(line.strip()) <= {"-"}), "")


def passed_over(pair):
    """Why SPES's runner would pass the pair over, in words, or None."""
    for which in ("q1", "q2"):
        for word in PASSED_OVER:
            if word in pair[which]:
                return f"SPES's runner passes over a pair whose {which} has {word.strip()}"
    return None


def read(work, pair, said, code):
    """(SPES's answer in our words, the note) for a run that ended by itself. `said` is what it printed."""
    got = named(work, pair["name"])
    if len(got) > 1:
        return "no answer", "SPES names the pair in more than one of its files: " + ", ".join(sorted(got))
    if got:
        (what, lines), = got.items()
        return what, reason(lines) if what in ("not compiled", "bug") else ""
    printed = [line.strip() for line in said.splitlines() if line.strip()]
    if "fail compile" in printed:
        return "not compiled", "SPES could not compile a query; its runner ends before it writes why"
    why = passed_over(pair)
    if why and "buggy in code" not in printed:
        return "passed over", why
    thrown = next((line for line in printed if line.startswith("Exception in thread")), None)   # an Error its runner does not catch
    last = next((line for line in reversed(printed) if not line.startswith(("at ", "..."))), "it said nothing")
    return "no answer", f"SPES names the pair in none of its files (exit {code}): {thrown or last}"


def main():
    for name in ("SPES_DIR", "SPES_Z3"):
        if not os.environ.get(name):
            sys.exit(f"spes.py: {name} is not set")
    spes, z3 = os.environ["SPES_DIR"], os.environ["SPES_Z3"]
    home = os.environ.get("SPES_JAVA_HOME") or os.environ.get("JAVA_HOME") or ""
    java = os.path.join(home, "bin", "java") if home else "java"
    with open(os.path.join(spes, "target", "classpath.txt")) as f:
        libraries = f.read().strip()
    cmd = [java, f"-Djava.library.path={z3}", "-cp", f"{spes}/target/classes:{libraries}:{z3}/com.microsoft.z3.jar",
           "SimpleQueryTests.SimpleAnalysis"]
    env = dict(os.environ)
    env["LD_LIBRARY_PATH"] = z3 + (":" + env["LD_LIBRARY_PATH"] if env.get("LD_LIBRARY_PATH") else "")

    def answer(item):
        work = tempfile.mkdtemp(prefix="spes-")
        try:
            os.mkdir(os.path.join(work, "testData"))
            with open(os.path.join(work, "testData", "calcite_tests.json"), "w", encoding="utf-8") as f:
                json.dump([item["pair"]], f)
            t0 = time.time()
            with open(os.path.join(work, "log"), "w") as log:
                p = subprocess.Popen(cmd, cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
                try:
                    p.wait(timeout=rows.T + rows.GRACE)
                    killed = False
                except subprocess.TimeoutExpired:
                    killed = True
                seconds = time.time() - t0
                stop(p)
            if killed:
                return "TIMEOUT", seconds, {"raw": "killed", "note": f"killed at {rows.T + rows.GRACE:g} s"}
            with open(os.path.join(work, "log"), encoding="utf-8", errors="replace") as f:
                said = f.read()
            what, note = read(work, item["pair"], said, p.returncode)
            return VERDICT.get(what, "ERROR"), seconds, {"raw": what, "note": note}
        finally:
            shutil.rmtree(work, ignore_errors=True)

    rows.main(answer)


if __name__ == "__main__":
    main()
