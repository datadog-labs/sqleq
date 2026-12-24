#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SQLution's bounded verification on what the suite's export/to_sqlution.py writes.

    python3 -I drivers/sqlution.py IN.jsonl OUT.jsonl

An item's `text` is the exporter's schema and the pair's two queries as one file, which is what
`bin/sqleq-sqlution` reads (the wrapper of ../../verieql-comparison/patches/sqlution-sqleq-input.patch,
in the checkout setup.sh patched). One JVM answers the slot's pairs, a path at a time: it is
started and warmed before the first pair, and a pair's `seconds` run from handing the JVM the
path to its answer. The JVM steps the bound 1, 2, ... up to $SQLUTION_BOUND and answers at `T`
seconds at the latest (a second more if Z3 is slow to stop); a pair with no answer at
`T + grace` is killed with its JVM. A JVM that had to give up a running bound exits after its
answer; the next pair has a new one, whose start is in no pair's time.

    the wrapper's verdict   the row
    NEQ                     NEQ, k the bound that found the counterexample, cex its rows
    BOUNDED                 BOUNDED, k the largest bound with no counterexample (distinct rows a table)
    EQ                      EQ: the two plans are identical, SQLution's shortcut; it claims nothing else for all databases
    UNSUPPORTED, UNKNOWN, TIMEOUT, ERROR   the same; no answer in time is TIMEOUT, a JVM that ended is ERROR

A BOUNDED row says why the bound after `k` gave no answer, as `stopped`:

    time     the bound k + 1 did not finish within the limit
    cap      k is $SQLUTION_BOUND
    failed   the bound k + 1 failed: SQLution does not take the pair at that bound, crashed, or Z3
             gave up before the time was up; `failed_bound` is k + 1 and `note` has what it said
    memory   the JVM ran out of memory at the bound k + 1 (`failed_bound`)

so that a search that stopped because the tool failed is told apart from one that ran out of
time. `raw` is the wrapper's verdict. `cex` is the wrapper's INSERTs with tables and columns
named as the case file names them; where a name is not the case file's, `cex` is null, `model`
has the wrapper's INSERTs, and `note` says why.
"""
import json
import os
import re
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import case_names   # noqa: E402
import rows         # noqa: E402

START = 300    # seconds for a JVM to start and warm up
INSERT = re.compile(r"(?is)\s*INSERT\s+INTO\s+(%s)\s*\((.*?)\)\s*VALUES\s*\((.*)\)\s*;?\s*$" % case_names.NAME)


class Jvm:
    def __init__(self):
        env = dict(os.environ)
        if env.get("SQLUTION_JAVA_HOME"):
            env["JAVA_HOME"] = env["SQLUTION_JAVA_HOME"]
        tool = os.path.join(env["SQLUTION_DIR"], "sqlution")   # config.sh
        args = [os.path.join(tool, "bin", "sqleq-sqlution"), "--timeout=%g" % rows.T, "--max-bound=%s" % env["SQLUTION_BOUND"]]
        # SQLution reads sqlsolver.properties from the working directory, as in its own runs
        self.p = subprocess.Popen(args, cwd=tool, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
                                  start_new_session=True)
        self.buf = b""
        t0 = time.monotonic()
        while True:   # what comes before READY is the JVM's own
            said = self.line(START - (time.monotonic() - t0))
            if said == "READY":
                break
            if said is None:
                self.kill()
                raise RuntimeError("bin/sqleq-sqlution did not start")
            print("jvm %d before READY: %s" % (self.p.pid, said), file=sys.stderr, flush=True)
        print("jvm %d ready in %.1f s" % (self.p.pid, time.monotonic() - t0), file=sys.stderr, flush=True)

    def line(self, secs):
        """The next line of the JVM's stdout, or None at its end or after secs seconds."""
        end = time.monotonic() + secs
        while b"\n" not in self.buf:
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.p.stdout], [], [], left)[0]:
                return None
            b = os.read(self.p.stdout.fileno(), 65536)
            if not b:
                return None
            self.buf += b
        line, self.buf = self.buf.split(b"\n", 1)
        return line.decode(errors="replace").strip()

    def kill(self):
        try:
            os.killpg(self.p.pid, signal.SIGKILL)
        except OSError:
            pass
        self.p.wait()


def stopped(k, note):
    """Why a BOUNDED answer has no bound k + 1: the fields a row adds."""
    if re.match(r"bound \d+: ", note):
        return {"stopped": "failed", "failed_bound": k + 1}
    if note.startswith("out of memory at bound"):
        return {"stopped": "memory", "failed_bound": k + 1}
    if note.startswith("the bound cap"):
        return {"stopped": "cap"}
    return {"stopped": "time"}


def inserts(cex, names):
    """The wrapper's `INSERT INTO "t" ("a", …) VALUES (…);` in the case file's names."""
    out = []
    for statement in cex:
        m = INSERT.match(statement)
        if not m:
            raise case_names.Unknown("an INSERT that is not `INSERT INTO t (…) VALUES (…)`")
        out.append(names.insert(m.group(1), case_names.values(m.group(2)), case_names.values(m.group(3))))
    return out


def one(jvm, item, path):
    """((verdict, seconds, the row's other fields), what becomes of the JVM: reuse, exit or kill)."""
    with open(path, "w", encoding="utf-8") as f:
        f.write(item["text"])
    t0 = time.monotonic()
    try:
        jvm.p.stdin.write((path + "\n").encode())
        line = jvm.line(rows.T + rows.GRACE)
    except (BrokenPipeError, OSError):
        line = None
    seconds = time.monotonic() - t0
    if line is None:
        if jvm.p.poll() is not None:
            return ("ERROR", seconds, {"raw": None, "note": "the JVM ended (%s)" % jvm.p.returncode}), "kill"
        return ("TIMEOUT", seconds, {"raw": None, "note": "killed at %g s" % (rows.T + rows.GRACE)}), "kill"
    try:
        d = json.loads(line)
        verdict, note = d["verdict"], d.get("note") or ""
    except (ValueError, KeyError, TypeError):
        return ("ERROR", seconds, {"raw": None, "note": "the wrapper printed no answer: %s" % line[:200]}), "kill"
    more = {"raw": verdict, "note": note}
    if verdict not in rows.VERDICTS:
        return ("ERROR", seconds, dict(more, note="the wrapper's verdict %s: %s" % (verdict, note))), "exit" if d.get("exit") else "reuse"
    if verdict in ("NEQ", "BOUNDED"):
        more["k"] = d.get("k")
    if verdict == "BOUNDED":
        more.update(stopped(d.get("k") or 0, note))
    if verdict == "NEQ" and d.get("cex") is not None:
        try:
            more["cex"] = inserts(d["cex"], case_names.of_item(item))
        except (case_names.Unknown, OSError, KeyError, TypeError) as e:
            more["model"] = d["cex"]
            more["note"] = "; ".join(x for x in (note, "the counterexample is not written in the case file's names: %s" % rows.first(e)) if x)
    return (verdict, seconds, more), "exit" if d.get("exit") else "reuse"


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: %s IN.jsonl OUT.jsonl" % sys.argv[0])
    todo = rows.items(sys.argv[1])
    out = rows.Rows(sys.argv[2])
    work = tempfile.mkdtemp(prefix="sqlution-")
    jvm = None
    try:
        for n, item in enumerate(todo):
            if jvm is None:
                jvm = Jvm()
                out.mark()   # the JVM's start and warm-up are no pair's
            path = os.path.join(work, "%05d.sql" % n)
            try:
                (verdict, seconds, more), then = one(jvm, item, path)
            except Exception as e:   # the driver's own fault, not the tool's word
                (verdict, seconds, more), then = ("ERROR", None, {"note": "driver: %s: %s" % (type(e).__name__, rows.first(e)),
                                                                  "driver_error": True}), "kill"
            out.emit(item["case"], verdict, seconds, **more)
            if os.path.exists(path):
                os.remove(path)
            if then != "reuse":
                if then == "exit":   # it exits by itself: the bound still running cannot be stopped
                    try:
                        jvm.p.wait(10)
                    except subprocess.TimeoutExpired:
                        pass
                jvm.kill()
                jvm = None
    finally:
        if jvm is not None:
            try:
                jvm.p.stdin.close()
            except OSError:
                pass
            jvm.kill()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
