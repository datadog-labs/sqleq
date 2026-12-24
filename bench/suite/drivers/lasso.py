#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""LASSO on the pairs the suite's export/to_lasso.py writes, a pair at a time, as its own
evaluation runs one.

    $LASSO_PY -I drivers/lasso.py IN.jsonl OUT.jsonl
    $LASSO_PY -I drivers/lasso.py --worker TAG       # the process that answers pairs (internal)

An item's `line` holds what LASSO's experiments/evaluate_lasso.py (process_item) picks of the
exporter's benchmark for a pair: `ddl`, `gold` (the first query), `pred` (the second) and
`dialect` (sqlite, postgres or mysql). The pair is answered by that file's own
`lasso_worker(ddl, gold, {"p": pred}, dialect, timeout)`: databases for the gold query, then for
the prediction, each tried by LASSO's execution tester. LASSO only refutes.

The engines are LASSO's own choice for each dialect: SQLite in memory; PGlite, a PostgreSQL
under Node.js that LASSO starts itself (no PostgreSQL server is used); and, for MySQL, the
server of $SQLEQ_MYSQL_URL, which every slot shares. Nothing of LASSO is changed. Two things are
set from outside, each through a name LASSO looks up when it runs:

- `lasso_worker` passes its tester no connection, so the tester would look for root/"test" on
  port 33060. Here the tester's `execution_test_batch` gets `db_config` from $SQLEQ_MYSQL_URL
  (which holds a password: read from the environment in each process, never on a command line,
  and taken out of every answer);
- its MySQL scratch databases are named `test_db_<uuid>`; here `test_db_<slot>_<uuid>`, so that
  what a killed pair leaves on the shared server is found and dropped by the slot's name.

One worker answers the slot's pairs one after another (LASSO keeps its PGlite between pairs, and
so does this). When a worker has started, and before the first pair of a dialect, it runs one
trivial pair of that dialect, so that starting PGlite or connecting is in no pair's time: a
pair's `seconds` run from the moment it is sent to the worker. A pair has T s, which is also
LASSO's own limit for each of its data generation calls; a worker that has not answered at T +
the run's grace is killed with everything below it (py-pglite starts PGlite's Node.js in a
session of its own, so the worker's process group alone would leave it running) and its
directory removed, and a new one started for the next pair. A pair that gets no worker (one that
does not come up, or does not answer its trivial pair) has an ERROR row with `driver_error`.

Verdicts:

    NEQ          LASSO's NEQ: a database of its on which its tester gives the queries different rows
    UNKNOWN      its EQ_EXEC (no database told them apart), its NEQ_SCO (the results differ in
                 column order only, which LASSO does not count), or no database tried
    UNSUPPORTED  its ERROR_* statuses: a query or the schema fails in its engine
    TIMEOUT      a data generation call of its ran out of time and nothing was refuted, or the
                 worker was killed
    ERROR        its `global_error`, an exception, or a worker that ended without an answer

`cex` is LASSO's dataset, cut at the `;` outside quotes (a string of its can hold a line break),
each INSERT with the table and columns as the case file writes them (case_names.py: LASSO writes
every name in double quotes, which MySQL reads as strings) and the values as LASSO wrote them;
where the case file has no such name, `cex` is null and `model` has LASSO's statements. On MySQL
its tester loads the rows with `sql_mode = 'ANSI_QUOTES'`, which turns strict mode off: a value
out of a column's range is stored there as the nearest one the column holds, where a server as
installed refuses the row. `raw` is LASSO's own status.
"""
import collections
import json
import os
import select
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import types

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import case_names   # noqa: E402
import engines      # noqa: E402
import rows         # noqa: E402
sys.path.remove(HERE)   # this file has its tool's name: `import` must find the tool, not this file

START = 25.0      # s for a worker to come up, and again to answer its trivial pair (about 1 s on a free machine)
WAIT = 55.0       # s a pair may wait for a worker: slot_worker.py stops a driver with no row for 60 s past a pair's own time
STARTS = 3        # pairs in a row that got no worker before the rest of the pairs are given up
ENGINES = ("sqlite", "postgres", "mysql")


def statements(sql):
    """A script's statements, cut at `;` outside quotes, each with its `;`."""
    out, cur, quote = [], [], None
    for ch in sql:
        if quote:
            quote = None if ch == quote else quote   # '' and "" reopen at once
        elif ch in "'\"":
            quote = ch
        elif ch == ";":
            out.append("".join(cur).strip() + ";")
            cur = []
            continue
        cur.append(ch)
    out.append("".join(cur).strip())
    return [x for x in out if x not in ("", ";")]


def descendants(pid):
    """Every process below `pid`, whatever its session or group."""
    kids = collections.defaultdict(list)
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                with open("/proc/%s/stat" % d) as f:
                    kids[int(f.read().rsplit(")", 1)[1].split()[1])].append(int(d))
            except (OSError, ValueError, IndexError):
                pass
    out, todo = [], [pid]
    while todo:
        for k in kids.get(todo.pop(), []):
            out.append(k)
            todo.append(k)
    return out


# ---- the worker


def answer(E, req, T):
    if "warm" in req:
        from execution_tester import execution_test_batch
        r = execution_test_batch(schema="CREATE TABLE warm_t (a INT);", dataset="INSERT INTO warm_t (a) VALUES (1);",
                                 gold_sql="SELECT a FROM warm_t", prediction_sqls=["SELECT a FROM warm_t"],
                                 dialect=req["warm"])
        return {"warm": req["warm"], "status": r[0]["status"], "reason": rows.first(r[0].get("reason") or "")}
    out = E.lasso_worker(req["ddl"], req["gold"], {"p": req["pred"]}, req["dialect"], timeout=max(1, int(T)))
    if out.get("global_error"):
        return {"verdict": "ERROR", "cex": None, "note": rows.first(out["global_error"]), "raw": "global_error"}
    st = out["predictions"]["p"]
    status = st["status"]
    res = st.get("execution_result") or {}
    reason = rows.first(res.get("reason") or res.get("error") or res.get("error_message") or "")
    gold_err = rows.first((out.get("gold_meta") or {}).get("error_message") or "")
    made = ["%s: %s in %.2fs" % (r.get("query_type"), r.get("num_datasets"), float(r.get("data_gen_time") or 0))
            + (" (%s)" % rows.first(r["error_message"], 120) if r.get("error_message") else "")
            for r in out.get("datagen_records", [])]
    note = "; ".join(x for x in (reason, "databases made, " + ", ".join(made) if made else "") if x)
    if status == "NEQ":
        where = "%s's database (%s)" % (st.get("dataset_source"), st.get("dataset_strategy"))
        return {"verdict": "NEQ", "cex": statements(st.get("dataset_sql") or ""), "note": "%s: %s" % (where, reason), "raw": status}
    timed = st.get("timeout") or "Timeout after" in gold_err or "Timeout after" in (st.get("error_message") or "")
    if status.startswith("ERROR"):
        return {"verdict": "UNSUPPORTED", "cex": None, "note": "%s: %s" % (status, note), "raw": status}
    if status == "unrefuted":   # no database was tried on the pair
        err = rows.first(st.get("error_message") or gold_err)
        return {"verdict": "TIMEOUT" if timed else "UNKNOWN", "cex": None, "note": "no database tried: %s" % (err or note), "raw": status}
    if timed:
        return {"verdict": "TIMEOUT", "cex": None, "note": "%s, and a data generation call timed out: %s" % (status, note), "raw": status}
    said = {"EQ_EXEC": "no generated database tells them apart",
            "NEQ_SCO": "the results differ in column order only, which LASSO does not count"}.get(status, status)
    return {"verdict": "UNKNOWN", "cex": None, "note": "%s; %s" % (said, note), "raw": status}


def worker(tag):
    lasso, T = os.environ["LASSO_DIR"], rows.T
    for d in ("experiments", "sql-execution-tester", "src"):
        sys.path.insert(0, os.path.join(lasso, d))
    answers = os.fdopen(os.dup(1), "w")        # the answers' channel
    os.dup2(2, 1)                              # whatever LASSO prints goes to the log
    sys.stdout = sys.stderr
    import db_connection
    import execution_tester
    uuid4 = db_connection.uuid.uuid4

    class Tagged:
        def __init__(self, u):
            self.u = u
        hex = property(lambda self: "%s_%s" % (tag, self.u.hex))
        __str__ = lambda self: str(self.u)   # noqa: E731

    db_connection.uuid = types.SimpleNamespace(uuid4=lambda: Tagged(uuid4()))
    config = engines.mysql_server() if os.environ.get("SQLEQ_MYSQL_URL") else None
    batch = execution_tester.execution_test_batch

    def with_server(*a, **kw):
        if kw.get("dialect") == "mysql" and config and not kw.get("db_config"):
            kw["db_config"] = config
        return batch(*a, **kw)

    execution_tester.execution_test_batch = with_server
    import evaluate_lasso as E
    answers.write("READY\n")
    answers.flush()
    for line in sys.stdin:
        req = json.loads(line)
        try:
            res = answer(E, req, T)
        except BaseException as e:   # one pair never ends the worker
            if isinstance(e, KeyboardInterrupt):
                raise
            res = {"verdict": "ERROR", "cex": None, "note": "%s: %s" % (type(e).__name__, rows.first(e)), "raw": "raised"}
        answers.write(engines.masked(json.dumps(res, ensure_ascii=False, default=str)) + "\n")
        answers.flush()


# ---- the slot's pairs


class Worker:
    def __init__(self, tag, work):
        self.warm = {}   # dialect -> what its trivial pair said
        self.dir = tempfile.mkdtemp(prefix="w-", dir=work)   # what the worker and its PGlite write, removed with it
        t0 = time.time()
        self.p = subprocess.Popen([sys.executable, "-I", os.path.abspath(__file__), "--worker", tag], cwd=self.dir,
                                  env=dict(os.environ, TMPDIR=self.dir), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                  universal_newlines=True, bufsize=1, start_new_session=True)
        if self.read(START) != "READY":
            self.kill()
            raise RuntimeError("the LASSO worker did not come up in %g s" % START)
        print("lasso.py: worker up in %.1f s" % (time.time() - t0), file=sys.stderr, flush=True)

    def warmed(self, dialect):
        if dialect not in self.warm:
            t0 = time.time()
            said = self.ask({"warm": dialect}, START)
            if said is None:
                self.kill()
                raise RuntimeError("the LASSO worker did not answer its trivial %s pair in %g s" % (dialect, START))
            self.warm[dialect] = said
            print("lasso.py: worker warm for %s in %.1f s: %s" % (dialect, time.time() - t0, said), file=sys.stderr, flush=True)

    def read(self, seconds):
        end = time.time() + seconds
        while True:
            left = end - time.time()
            if left <= 0 or not select.select([self.p.stdout], [], [], left)[0]:
                return None
            line = self.p.stdout.readline()
            if not line:
                return None   # the worker is gone
            if line.strip():
                return line.strip()

    def ask(self, req, seconds):
        try:
            self.p.stdin.write(json.dumps(req, ensure_ascii=False) + "\n")
            self.p.stdin.flush()
        except (BrokenPipeError, OSError):
            return None
        line = self.read(seconds)
        try:
            return json.loads(line) if line else None
        except ValueError:
            return None

    def kill(self, below=None):
        below = descendants(self.p.pid) if below is None else below
        try:
            os.killpg(self.p.pid, signal.SIGKILL)
        except OSError:
            pass
        self.p.wait()
        for k in below:   # what the worker started outside its process group
            try:
                os.kill(k, signal.SIGKILL)
            except OSError:
                pass
        shutil.rmtree(self.dir, ignore_errors=True)

    def end(self):
        """Let the worker end by itself (LASSO stops its PGlite), then make sure of all below it."""
        below = descendants(self.p.pid)
        try:
            self.p.stdin.close()
            self.p.wait(timeout=20)
        except (subprocess.TimeoutExpired, OSError):
            pass
        self.kill(below)


def sweep(mysql, tag):
    """Drop LASSO's scratch databases of this slot on MySQL."""
    if mysql is not None:
        try:
            return mysql.drop(mysql.databases("test_db_%s_" % tag))
        except Exception as e:
            print("lasso.py: could not clean up on MySQL: %s" % engines.masked(rows.first(e)), file=sys.stderr)
    return []


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: %s IN.jsonl OUT.jsonl" % sys.argv[0])
    todo, out, tag = rows.items(sys.argv[1]), rows.Rows(sys.argv[2]), engines.tag()
    if not todo:
        return
    mysql = None
    if any(i["line"].get("dialect") == "mysql" for i in todo) and os.environ.get("SQLEQ_MYSQL_URL"):
        try:   # only for dropping what a killed pair leaves
            mysql = engines.Mysql()
        except Exception as e:
            print("lasso.py: no connection for cleaning up on MySQL: %s" % engines.masked(rows.first(e)), file=sys.stderr)
    sweep(mysql, tag)   # what a driver that was killed left
    work = tempfile.mkdtemp(prefix="lasso-")
    w, failed, lacks, last = None, 0, None, time.time()
    try:
        for item in todo:
            line = item["line"]
            dialect = line.get("dialect")
            if dialect not in ENGINES:
                out.emit(item["case"], "ERROR", 0.0, note="driver: no engine for %s: LASSO has none" % dialect, driver_error=True)
                last = time.time()
                continue
            why, tries = lacks, 0
            while why is None and (w is None or dialect not in w.warm):
                try:
                    w = w or Worker(tag, work)
                    w.warmed(dialect)
                    failed = 0
                except RuntimeError as e:
                    w, tries = None, tries + 1
                    print("lasso.py: %s" % e, file=sys.stderr, flush=True)
                    if tries > 1 or time.time() - last + 2 * START > WAIT:   # one more start only if this pair's row is not due before it
                        why, failed = str(e), failed + 1
                        if failed >= STARTS:
                            lacks = "%s (no worker for %d pairs in a row: not tried again)" % (e, failed)
                out.mark()   # a worker's start and its trivial pair are no pair's
            if why:
                out.emit(item["case"], "ERROR", 0.0, note="driver: %s" % why, driver_error=True)
                last = time.time()
                continue
            t0 = time.time()
            row = w.ask(line, rows.T + rows.GRACE)
            seconds = time.time() - t0
            if row is None:
                gone = w.p.poll() is not None
                w.kill()
                w = None
                if dialect == "mysql":
                    left = sweep(mysql, tag)
                    if left:
                        print("lasso.py: dropped %d scratch databases of the killed worker" % len(left), file=sys.stderr, flush=True)
                if gone and seconds < rows.T:
                    row = {"verdict": "ERROR", "cex": None, "raw": "no answer", "note": "the worker ended without an answer"}
                else:
                    row = {"verdict": "TIMEOUT", "cex": None, "raw": "killed", "note": "killed at %g s" % (rows.T + rows.GRACE)}
            more, note, cex = {"raw": row.get("raw")}, row.get("note") or "", None
            if row.get("cex") is not None:
                try:
                    names = case_names.of_item(item)
                    cex = [engines.respelled(s, names) for s in row["cex"]]
                except (case_names.Unknown, OSError, KeyError) as e:
                    more["model"] = row["cex"]
                    note = "; ".join(x for x in (note, "the counterexample is not written in the case file's names: %s"
                                                 % rows.first(e)) if x)
            out.emit(item["case"], row["verdict"], seconds, cex=cex, note=note, **more)
            last = time.time()
    finally:
        if w is not None:
            w.end()
        left = sweep(mysql, tag)
        if left:
            print("lasso.py: dropped %d scratch databases of %s at the end" % (len(left), tag), file=sys.stderr)
        if mysql is not None:
            mysql.close()
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--worker":
        worker(sys.argv[2])
    else:
        main()
