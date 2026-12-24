#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SQLWitness (An and Rigger, SIGMOD 2027) on the lines the suite's export/to_sqlwitness.py writes.

    $SQLWITNESS_PY -I drivers/sqlwitness.py IN.jsonl OUT.jsonl
    $SQLWITNESS_PY -s -P drivers/sqlwitness.py --pair FILE     # one pair: what the driver starts (internal)

An item's `line` holds the arguments of `sqlwitness.counterexample(schema, constraints, q1, q2,
dialect=...)`, and they are handed over as they are, with SQLWitness's defaults (sequential
search, Boolean coverage, Laplace stop at risk 0.05), random and hash seeds 0 (a pair searches
the same way each run) and, as its budget, what is left of T when the search starts. SQLWitness
only refutes: it makes databases, loads each into an engine, and runs both queries there.

The engine is the one the line's `dialect` names:

    postgresql   a PostgreSQL of the slot's own ($PG_BIN, under $TMPDIR), one database
    mysql        the MySQL server of $SQLEQ_MYSQL_URL, which every slot shares
    sqlite       a file in the pair's scratch directory

A pair runs in a process of its own (so `seconds` has its start), in a session of its own, and
is killed with all it started at T + the run's grace. Three things are set from outside, each
through a name SQLWitness looks up when it runs, and nothing of its search is touched:

- its tables are made in the case's column order (../../verieql-comparison/sqlwitness_run.py,
  keep_column_order: SQLWitness puts a table's key columns first, which `SELECT *` would see),
  from the `order` the exporter writes for that;
- its scratch database, schema or file is named after its process id: `worker_db_<pid>`. Here
  that name has the slot's in it too, `worker_db_<slot>_<pid>`, so that what a killed pair
  leaves on the shared MySQL server is found and dropped by the slot's name;
- its connection is $SQLWITNESS_POSTGRES_URL or $SQLWITNESS_MYSQL_URL, as its own runner reads
  them. On MySQL it makes its database itself, in the server's default collation.

Verdicts (SQLWitness answers found or not found; the rest is read from what it prints, as
../../verieql-comparison/sqlwitness_run.py reads it):

    NEQ          a database on which the engine gives the queries different rows: as bags, or as
                 lists under an outer ORDER BY (`note` says when only the order differs)
    UNKNOWN      no counterexample when the search stopped (Laplace stop, or the budget used up)
    UNSUPPORTED  the engine fails a query on every database tried (SQLWitness reads a failed
                 query as an empty result, so this would be a counterexample)
    ERROR        a query fails only on some databases, its tables are refused, or a crash
    TIMEOUT      killed at T + grace

`cex` is one INSERT a row, with the tables and columns as the case file writes them
(case_names.py; SQLWitness has every name in lower case) and each value as a literal of the
engine; where the case file has no such name, `cex` is null and `model` has the rows under
SQLWitness's names. `raw` is SQLWitness's own answer: `refuted` or `not refuted`.
"""
import contextlib
import datetime
import decimal
import json
import math
import os
import random
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import case_names   # noqa: E402
import engines      # noqa: E402
import rows         # noqa: E402
sys.path.remove(HERE)   # this file has its tool's name: `import` must find the tool, not this file

HARNESS = os.path.join(os.path.dirname(os.path.dirname(HERE)), "verieql-comparison")
ENGINE = {"postgresql": "PostgreSQL", "mysql": "MySQL", "sqlite": "SQLite"}


# ---- one pair, in a process of its own


class _Pid:
    """This process's id with the slot's name before it, wherever SQLWitness writes it into a name."""

    def __init__(self, tag):
        self.tag = tag

    def __str__(self):
        return "%s_%d" % (self.tag, os.getpid())


class _Os:
    """`os` as SQLWitness's search sees it: all of it, with a process id that names the slot."""

    def __init__(self, tag):
        self._pid = _Pid(tag)

    def __getattr__(self, name):
        return getattr(os, name)

    def getpid(self):
        return self._pid


def literal(v, dialect):
    """A value of SQLWitness's database as a literal of the engine."""
    if v is None:
        return "NULL"
    if isinstance(v, bool):
        return ("1" if v else "0") if dialect == "sqlite" else ("true" if v else "false")
    if isinstance(v, (int, decimal.Decimal)):
        return str(v)
    if isinstance(v, float):
        if math.isfinite(v):
            return repr(v)
        if dialect == "postgresql":
            return "'%s'::float8" % v
        return "NULL" if math.isnan(v) or dialect == "mysql" else ("9e999" if v > 0 else "-9e999")
    if isinstance(v, datetime.datetime):
        return "'%s'" % v.isoformat(" ")
    if isinstance(v, (datetime.date, datetime.time)):
        return "'%s'" % v.isoformat()
    if isinstance(v, (bytes, bytearray)):
        return ("'\\x%s'::bytea" if dialect == "postgresql" else "x'%s'") % bytes(v).hex()
    text = str(v).replace("'", "''")
    return "'%s'" % (text.replace("\\", "\\\\") if dialect == "mysql" else text)


def tables(data, order, dialect):
    """SQLWitness's database ({table: [columns, row, ...]}) as [{"table", "columns", "rows"}], the
    tables in the case's order and each value a literal."""
    out = []
    for t in order:
        cols, *found = data.get(t) or [[]]
        if found:
            out.append({"table": t, "columns": list(cols), "rows": [[literal(v, dialect) for v in r] for r in found]})
    return out


def one(line):
    """SQLWitness's answer on one pair: {"verdict", "raw", "note"}, and `tables` with a NEQ."""
    sys.path.insert(0, HARNESS)
    import sqlwitness_run as R
    sys.path.remove(HARNESS)
    import sqlwitness
    deadline, dialect = float(os.environ["SW_DEADLINE"]), line["dialect"]
    engine = ENGINE[dialect]
    q1, q2 = line["pair"]
    if os.environ.get("SUITE_SW_TAG"):
        sqlwitness.os = _Os(os.environ["SUITE_SW_TAG"])
    R.keep_column_order(line["order"])
    # under an outer ORDER BY SQLWitness compares the results as lists: note when only the order differs
    order_only, ordered_eq = [], sqlwitness._results_equal_ordered_normalized

    def watched(r1, r2, *a, **kw):
        eq = ordered_eq(r1, r2, *a, **kw)
        order_only.append(not eq and sqlwitness._results_equal_normalized(r1, r2))
        return eq
    sqlwitness._results_equal_ordered_normalized = watched
    log = R.Log()
    random.seed(0)
    with contextlib.redirect_stdout(log):
        refuted, data, _, _ = sqlwitness.counterexample(
            line["schema"], line["constraints"], q1, q2, timeout=max(deadline - time.time(), 0.01), dialect=dialect)
    log.write("\n")
    raw = "refuted" if refuted else "not refuted"
    it = "%d iterations" % log.iters
    failed = [i for i in (0, 1) if log.fails[i]]
    always = [i for i in failed if log.fails[i] == log.iters]
    why = "; ".join("query %d fails on %s in %d of %s: %s" % (i + 1, engine, log.fails[i], it, log.err[i]) for i in failed)
    if log.setup:
        return {"verdict": "ERROR", "raw": raw, "note": log.setup}
    if refuted and log.cex_err:
        # a failed query counts as an empty result in SQLWitness: no counterexample of ours
        return {"verdict": "UNSUPPORTED" if always else "ERROR", "raw": raw, "note": why}
    if refuted and log.refused_now:
        return {"verdict": "ERROR", "raw": raw, "note": "%s refused the counterexample's rows" % engine}
    if refuted:
        note = "found in " + it
        if order_only and order_only[-1]:
            note = "the results differ only in row order (an outer ORDER BY: compared as lists); " + note
        return {"verdict": "NEQ", "raw": raw, "tables": tables(data, line["order"], dialect), "note": note}
    if always:
        return {"verdict": "UNSUPPORTED", "raw": raw, "note": why}
    if log.iters == 0 and q1.strip() == q2.strip():
        return {"verdict": "UNKNOWN", "raw": raw, "note": "the same query twice: no search"}
    head = "no counterexample in %s: %s" % (it, log.stop or "search ended")
    if log.refused:
        head += "; %s refused the rows of %d of %s" % (engine, log.refused, it)
    return {"verdict": "UNKNOWN", "raw": raw, "note": "; ".join([head] + ([why] if why else []))}


def child(path):
    undate = lambda o: datetime.date.fromisoformat(o["$date"]) if set(o) == {"$date"} else o   # noqa: E731
    try:
        with open(path, encoding="utf-8") as f:
            r = one(json.load(f, object_hook=undate))
    except Exception as e:   # the tool crashed
        r = {"verdict": "ERROR", "raw": type(e).__name__, "note": ("%s: %s" % (type(e).__name__, e)).splitlines()[0]}
    sys.__stdout__.write(json.dumps(r, default=str) + "\n")
    sys.__stdout__.flush()
    os._exit(0)   # SQLWitness's engines and pools need no orderly exit


# ---- the slot's pairs


class Slot:
    pg = mysql = None
    lacks = {}   # dialect -> why the slot has no engine for it


def setup(todo):
    dialects = {i["line"].get("dialect") for i in todo}
    if "postgresql" in dialects:
        try:   # a killed pair's backend notices within 1 s; no statement outlives a pair
            Slot.pg = engines.Postgres(databases=["w0"], connections=28, options="-c client_connection_check_interval=1000 "
                                       "-c statement_timeout=%d" % int((rows.T + rows.GRACE + 10) * 1000))
        except Exception as e:
            Slot.lacks["postgresql"] = "%s: %s" % (type(e).__name__, rows.first(e))
    if "mysql" in dialects:
        if not os.environ.get("SQLEQ_MYSQL_URL"):
            Slot.lacks["mysql"] = "SQLEQ_MYSQL_URL is not set"
        else:
            try:   # only for dropping what a killed pair leaves: without it the pairs still run
                Slot.mysql = engines.Mysql()
                sweep()
            except Exception as e:
                print("sqlwitness.py: no connection for cleaning up on MySQL: %s" % engines.masked(rows.first(e)), file=sys.stderr)
                Slot.mysql = None


def sweep(pid=None):
    """Drop SQLWitness's scratch databases of this slot on MySQL: one pair's, or all of them."""
    if Slot.mysql is not None:
        try:
            prefix = "worker_db_%s_" % engines.tag()
            left = [n for n in Slot.mysql.databases(prefix) if pid is None or n == "%s%d" % (prefix, pid)]
            if left:
                Slot.mysql.drop(left)
                print("sqlwitness.py: dropped %d scratch databases of %s" % (len(left), "a killed pair" if pid else "this slot"),
                      file=sys.stderr, flush=True)
        except Exception as e:
            print("sqlwitness.py: could not clean up on MySQL: %s" % engines.masked(rows.first(e)), file=sys.stderr)


def answer(item):
    line = item["line"]
    dialect = line.get("dialect")
    if dialect not in ENGINE or dialect in Slot.lacks:
        why = Slot.lacks.get(dialect) or "this driver has no such engine"
        return "ERROR", 0.0, {"note": "driver: no engine for %s: %s" % (dialect, why), "driver_error": True}
    work = tempfile.mkdtemp(prefix="sw-")
    try:
        path = os.path.join(work, "pair.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(line, f)
        # -I but for a fixed hash seed (-E would drop it): with random.seed(0), a pair's search is the same each run
        env = {k: v for k, v in os.environ.items() if not k.startswith("PYTHON")}
        env.update(PYTHONHASHSEED="0", SUITE_SW_TAG=engines.tag())
        if dialect == "postgresql":
            env["SQLWITNESS_POSTGRES_URL"] = Slot.pg.url("w0", "postgresql+psycopg2")
        elif dialect == "mysql":   # the database it names is never opened: SQLWitness works in its own
            env["SQLWITNESS_MYSQL_URL"] = engines.mysql_url("mysql+pymysql", "sqlwitness_%s" % engines.tag())
        t0 = time.time()
        env["SW_DEADLINE"] = repr(t0 + rows.T)
        p = subprocess.Popen([sys.executable, "-s", "-P", os.path.abspath(__file__), "--pair", path], cwd=work, env=env,
                             stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True,
                             start_new_session=True)
        try:
            so, se = p.communicate(timeout=rows.T + rows.GRACE)
            killed = False
        except subprocess.TimeoutExpired:
            killed = True
        with contextlib.suppress(OSError):   # the pair's process and whatever it started
            os.killpg(p.pid, signal.SIGKILL)
        if killed:
            p.communicate()
        seconds = time.time() - t0
        if killed:   # a fresh database: no killed search's tables
            if dialect == "postgresql":
                Slot.pg.recreate("w0")
            elif dialect == "mysql":
                sweep(p.pid)
            return "TIMEOUT", seconds, {"note": "killed at %g s" % (rows.T + rows.GRACE), "raw": "killed"}
        so, se = engines.masked(so), engines.masked(se)
        said = [x for x in so.splitlines() if x.startswith("{")]
        if not said:
            errs = [x for x in se.splitlines() if x.strip()]
            return "ERROR", seconds, {"note": "exit %s: %s" % (p.returncode, errs[-1] if errs else "no output"), "raw": "no answer"}
        r = json.loads(said[-1])
        more = {"note": r.get("note", ""), "raw": r.get("raw")}
        if r["verdict"] == "NEQ":
            try:
                names = case_names.of_item(item)
                more["cex"] = [names.insert(t["table"], t["columns"], row) for t in r["tables"] for row in t["rows"]]
            except (case_names.Unknown, OSError, KeyError) as e:
                more["model"] = r["tables"]
                more["note"] = "; ".join(x for x in (more["note"], "the counterexample is not written in the case file's names: %s"
                                                     % rows.first(e)) if x)
        return r["verdict"], seconds, more
    finally:
        shutil.rmtree(work, ignore_errors=True)


def done():
    sweep()
    if Slot.mysql is not None:
        Slot.mysql.close()


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--pair":
        child(sys.argv[2])
    else:
        try:
            rows.main(answer, setup)
        finally:
            done()
