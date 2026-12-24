#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""ParSEval's `disprove` on the lines the suite's export/to_parseval.py writes.

    $PARSEVAL_PY -I drivers/parseval.py IN.jsonl OUT.jsonl
    $PARSEVAL_PY -I drivers/parseval.py --one FILE     # one pair: what the driver starts (internal)

An item's `line` holds the arguments of `disprove(q1, q2, ddl, dialect, connection)`, and the
first four are handed over as they are. `connection` is an engine of the kind `dialect` names,
where ParSEval runs both queries on the empty database and on each counterexample it finds:

    postgres   a PostgreSQL of the slot's own ($PG_BIN, under $TMPDIR). Each of ParSEval's runs
               there is in a schema of its own, in a transaction that is rolled back
    mysql      the database `parseval_<slot>` on the MySQL server of $SQLEQ_MYSQL_URL, which every
               slot shares; made when the driver starts, dropped when it ends. ParSEval makes its
               tables there for each run and drops them after
    sqlite     ParSEval's own: a database in memory for each run

ParSEval has no time limit of its own. A pair runs in a process of its own (so `seconds` has its
start), in a session of its own, and is killed with all it started at T + the run's grace.

One thing is set from outside, through a name ParSEval looks up when it runs. On MySQL it makes
and drops its tables under one lock of the server, `parseval_checks`, whatever the database. A
slot has a database of its own and answers one pair at a time, so here the lock has the slot's
name in it: a pair does not wait for the pairs of other slots. The connection's URL holds the
server's password: the pair's process reads it from its environment, and it is taken out of
whatever the process prints.

Verdicts, as ../../verieql-comparison/parseval_run.py has them:

    NEQ          ParSEval's NEQ. `note` says when the results differ only in row order (both
                 queries order their rows, so it compares lists, and the engine's own order
                 decides ties)
    UNKNOWN      its UNKNOWN: no counterexample found, the engine gives both queries the same
                 rows on every difference it found, or a query fails on its database. Never EQ
    UNSUPPORTED  its UNKNOWN "not translated" (SQL it gives no meaning), its SYNTAX_ERROR (a query
                 does not parse, names what the schema lacks, or the engine rejects it on empty
                 tables), its SchemaError or DDLError (it cannot read the schema, or the engine
                 rejects it)
    ERROR        any other exception, or a process that ended without an answer
    TIMEOUT      killed at T + grace

`cex` is ParSEval's own INSERT statements, cut where ParSEval cuts them for the engine, each
with its table and columns as the case file writes them (case_names.py: ParSEval quotes every
name, and names a PostgreSQL table with its schema, `"public"."t"`) and the values as ParSEval
wrote them; where the case file has no such name, `cex` is null and `model` has ParSEval's
statements. `raw` is ParSEval's verdict, or the name of what it raised.
"""
import contextlib
import json
import os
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

ENGINES = ("postgres", "mysql", "sqlite")


# ---- one pair, in a process of its own


def one(line):
    """ParSEval's answer on one pair: {"verdict", "raw", "note"}, and `inserts` with a NEQ."""
    sys.path.insert(0, os.path.join(os.environ["PARSEVAL_DIR"], "src"))
    from parseval import DDLError, SchemaError, disprove
    if os.environ.get("PARSEVAL_LOCK"):
        import parseval.db_manager
        parseval.db_manager._LOCK = os.environ["PARSEVAL_LOCK"]
    try:
        r = disprove(line["q1"], line["q2"], line["ddl"], line["dialect"], os.environ["PARSEVAL_URL"])
    except (SchemaError, DDLError) as e:
        return {"verdict": "UNSUPPORTED", "raw": type(e).__name__, "note": "%s: %s" % (type(e).__name__, rows.first(e))}
    reason = rows.first(r.error or "")
    if r.verdict == "NEQ":
        # both queries order their rows, so it compares lists: ties in the sort key can order rows two ways
        found = r.proof.results
        same_bag = found is not None and sorted(map(repr, found[0])) == sorted(map(repr, found[1]))
        # the statements as ParSEval itself cuts its dump before it loads them (db_manager.DatabaseManager.run)
        return {"verdict": "NEQ", "raw": r.verdict, "inserts": [s.rstrip(";") for s in r.proof.inserts.split(";\n") if s.strip()],
                "note": "the results differ only in row order" if same_bag else ""}
    if r.verdict == "SYNTAX_ERROR" or reason.startswith("not translated"):
        return {"verdict": "UNSUPPORTED", "raw": r.verdict, "note": reason}
    return {"verdict": "UNKNOWN", "raw": r.verdict, "note": reason or "parseval said %s" % r.verdict}


def child(path):
    try:
        with open(path, encoding="utf-8") as f:
            res = one(json.load(f))
    except Exception as e:   # a crash of the tool: its first line
        res = {"verdict": "ERROR", "raw": type(e).__name__, "note": "%s: %s" % (type(e).__name__, rows.first(e))}
    print(engines.masked(json.dumps(res, ensure_ascii=False, default=str)))


# ---- the slot's pairs


class Slot:
    pg = mysql = None
    lacks = {}   # dialect -> why the slot has no engine for it
    database = "parseval_%s" % engines.tag()   # on MySQL
    application = "parseval_%s" % engines.tag()   # the name its PostgreSQL connections carry


def setup(todo):
    dialects = {i["line"].get("dialect") for i in todo}
    if "postgres" in dialects:
        try:
            Slot.pg = engines.Postgres(connections=20)
        except Exception as e:
            Slot.lacks["postgres"] = "%s: %s" % (type(e).__name__, rows.first(e))
    if "mysql" in dialects:
        try:
            if not os.environ.get("SQLEQ_MYSQL_URL"):
                raise RuntimeError("SQLEQ_MYSQL_URL is not set")
            Slot.mysql = engines.Mysql()
            Slot.mysql.drop([Slot.database])   # what a driver that was killed left
            Slot.mysql.create(Slot.database)
        except Exception as e:
            Slot.lacks["mysql"] = engines.masked("%s: %s" % (type(e).__name__, rows.first(e)))


def url(dialect):
    if dialect == "postgres":   # its connections carry the slot's name, which `end` finds them by
        return Slot.pg.url(application_name=Slot.application)
    if dialect == "mysql":
        return engines.mysql_url("mysql", Slot.database)
    return "sqlite://"


def answer(item):
    line = item["line"]
    dialect = line.get("dialect")
    if dialect not in ENGINES or dialect in Slot.lacks:
        why = Slot.lacks.get(dialect) or "this driver has no such engine"
        return "ERROR", 0.0, {"note": "driver: no engine for %s: %s" % (dialect, why), "driver_error": True}
    work = tempfile.mkdtemp(prefix="pv-")
    try:
        path = os.path.join(work, "pair.json")
        with open(path, "w", encoding="utf-8") as f:
            json.dump(line, f)
        env = dict(os.environ, PARSEVAL_URL=url(dialect))
        if dialect == "mysql":
            env["PARSEVAL_LOCK"] = "parseval_checks_%s" % engines.tag()
        t0 = time.time()
        p = subprocess.Popen([sys.executable, "-I", os.path.abspath(__file__), "--one", path], cwd=work, env=env,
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
        if killed:   # what the pair still runs on the engine is ended, and what it left there goes
            if dialect == "postgres":
                Slot.pg.end(Slot.application)
            elif dialect == "mysql":
                Slot.mysql.drop([Slot.database])
                Slot.mysql.create(Slot.database)
            return "TIMEOUT", seconds, {"note": "killed at %g s" % (rows.T + rows.GRACE), "raw": "killed"}
        so, se = engines.masked(so), engines.masked(se)
        try:
            r = json.loads(so.strip().splitlines()[-1])
        except (ValueError, IndexError):
            errs = [x for x in se.splitlines() if x.strip()]
            return "ERROR", seconds, {"note": errs[-1] if errs else "exit %s" % p.returncode, "raw": "no answer"}
        more = {"note": r.get("note", ""), "raw": r.get("raw")}
        if r["verdict"] == "NEQ":
            try:
                names = case_names.of_item(item)
                more["cex"] = [engines.respelled(s, names) for s in r["inserts"]]
            except (case_names.Unknown, OSError, KeyError) as e:
                more["model"] = r["inserts"]
                more["note"] = "; ".join(x for x in (more["note"], "the counterexample is not written in the case file's names: %s"
                                                     % rows.first(e)) if x)
        return r["verdict"], seconds, more
    finally:
        shutil.rmtree(work, ignore_errors=True)


def done():
    if Slot.mysql is not None:
        try:
            Slot.mysql.drop([Slot.database])
        except Exception as e:
            print("parseval.py: could not drop %s: %s" % (Slot.database, engines.masked(rows.first(e))), file=sys.stderr)
        Slot.mysql.close()
    if Slot.pg is not None:
        left = Slot.pg.psql("SELECT nspname FROM pg_namespace WHERE nspname LIKE 'parseval\\_%'")
        if left:   # none, unless a run of ParSEval's was committed
            print("parseval.py: %d schemas of ParSEval's runs were left on the server: %s" % (len(left), left[:3]), file=sys.stderr)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--one":
        child(sys.argv[2])
    else:
        try:
            rows.main(answer, setup)
        finally:
            done()
