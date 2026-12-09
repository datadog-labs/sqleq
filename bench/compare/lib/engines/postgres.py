# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""PostgreSQL 17: a cluster of its own, started for the run and thrown away after it.

    engine = Engine().start()        # initdb + pg_ctl, under a temporary directory
    session = engine.session()       # a database of its own: one per thread
    session.evaluate(case, ["INSERT INTO t VALUES (1)"])
    engine.stop()

The binaries (`initdb`, `pg_ctl`, `psql`) are looked for in `$SQLEQ_PG_BIN` (the variable
`sqleq-fuzz` reads), then `$PG_BIN`, then on `PATH`. Each evaluation is one `psql` script in one
transaction, rolled back.

What is pinned: the cluster is `--locale=C`, UTF8; the session's time zone is UTC. The clock is not
pinned, so a query that reads `now()` is judged at the time it runs.

Two results are compared as `replay_cex.py` in `bench/verieql-comparison/` compares them: each
query once, in a MATERIALIZED common table expression, and `EXCEPT ALL` both ways. So PostgreSQL's
own equality decides: `2.0` is `2.00`, a NULL matches a NULL, and an integer column against a text
one is not compared at all.
"""
import os
import re
import secrets
import shutil
import subprocess
import tempfile
import threading

from .base import EngineError, Evaluation, Reference, first_line

FIELD, RECORD, NULL = "\x1f", "\x1e", "\x7fNULL\x7f"
ERROR = re.compile(r"(?:ERROR|FATAL):\s+([0-9A-Z]{5}):\s*(.*)")

# One row per FOREIGN KEY: child, parent, whether the parent has a CHECK or a reference of its
# own, and how many child rows have no parent row (MATCH SIMPLE: a row with a NULL is not held).
REFERENCES = '''
CREATE TEMP TABLE "bench references" (child text, parent text, guarded boolean, orphans bigint) ON COMMIT DROP;
DO $bench$
DECLARE
  c record; n bigint; held text; present text;
BEGIN
  FOR c IN SELECT con.conrelid, con.confrelid, con.conkey, con.confkey, cr.relname AS child, pr.relname AS parent
           FROM pg_constraint con
           JOIN pg_class cr ON cr.oid = con.conrelid
           JOIN pg_class pr ON pr.oid = con.confrelid
           WHERE con.contype = 'f' AND con.conparentid = 0
  LOOP
    SELECT string_agg(format('p.%I = c.%I', pa.attname, ca.attname), ' AND ' ORDER BY k.ord),
           string_agg(format('c.%I IS NOT NULL', ca.attname), ' AND ' ORDER BY k.ord)
      INTO held, present
      FROM unnest(c.conkey, c.confkey) WITH ORDINALITY AS k(child_col, parent_col, ord)
      JOIN pg_attribute ca ON ca.attrelid = c.conrelid AND ca.attnum = k.child_col
      JOIN pg_attribute pa ON pa.attrelid = c.confrelid AND pa.attnum = k.parent_col;
    EXECUTE format('SELECT count(*) FROM %s c WHERE %s AND NOT EXISTS (SELECT 1 FROM %s p WHERE %s)',
                   c.conrelid::regclass, present, c.confrelid::regclass, held) INTO n;
    INSERT INTO "bench references" VALUES (c.child, c.parent,
      EXISTS (SELECT 1 FROM pg_constraint x WHERE x.conrelid = c.confrelid AND x.contype IN ('c', 'f')), n);
  END LOOP;
END
$bench$;
SELECT child, parent, guarded, orphans FROM "bench references" ORDER BY 1, 2;
'''


def find_bin():
    for var in ("SQLEQ_PG_BIN", "PG_BIN"):
        d = os.environ.get(var)
        if d:
            if not os.path.exists(os.path.join(d, "initdb")):
                raise EngineError(f"${var} is {d}, which has no initdb")
            return d
    p = shutil.which("initdb")
    if not p:
        raise EngineError("no PostgreSQL found: set SQLEQ_PG_BIN to the directory of initdb, pg_ctl and psql")
    return os.path.dirname(p)


def compare_sql(a, b):
    """PostgreSQL's own comparison of the two results, each query run once: how many rows each has,
    and how many of each the other lacks, as bags."""
    return (f'WITH "result 1" AS MATERIALIZED (\n{a}\n), "result 2" AS MATERIALIZED (\n{b}\n)\n'
            'SELECT (SELECT count(*) FROM "result 1"), (SELECT count(*) FROM "result 2"),\n'
            '       (SELECT count(*) FROM (TABLE "result 1" EXCEPT ALL TABLE "result 2") "only 1"),\n'
            '       (SELECT count(*) FROM (TABLE "result 2" EXCEPT ALL TABLE "result 1") "only 2");')


class Engine:
    name = "postgres"

    def __init__(self, timeout=60.0, any_version=False, **_):
        self.timeout = timeout
        self.any_version = any_version
        self.bin = self.dir = self.sock = self.version = None
        self._n = 0
        self._lock = threading.Lock()

    def start(self):
        self.bin = find_bin()
        self.dir = tempfile.mkdtemp(prefix="bcmp")
        if len(self.dir) > 70:   # a socket's path is at most about a hundred bytes
            shutil.rmtree(self.dir, ignore_errors=True)
            self.dir = tempfile.mkdtemp(prefix="bcmp", dir="/tmp")
        data, self.sock = os.path.join(self.dir, "d"), os.path.join(self.dir, "s")
        os.mkdir(self.sock)
        try:
            subprocess.run([os.path.join(self.bin, "initdb"), "-D", data, "-U", "postgres", "--no-sync",
                            "-E", "UTF8", "--locale=C"], check=True, capture_output=True)
            subprocess.run([os.path.join(self.bin, "pg_ctl"), "-D", data, "-w", "-l", os.path.join(self.dir, "log"),
                            "-o", f"-k {self.sock} -c listen_addresses='' -c fsync=off -c max_connections=100",
                            "start"], check=True, capture_output=True)
        except (OSError, subprocess.CalledProcessError) as e:
            err = getattr(e, "stderr", b"") or b""
            shutil.rmtree(self.dir, ignore_errors=True)
            raise EngineError(f"PostgreSQL does not start: {first_line(err.decode(errors='replace')) or e}") from None
        rc, out, err = self._psql("postgres", "SHOW server_version;", stop=False)
        self.version = out.strip()
        if not self.version.startswith("17.") and not self.any_version:
            self.stop()
            raise EngineError(f"PostgreSQL {self.version}: the comparison is about PostgreSQL 17")
        return self

    def stop(self):
        if self.dir:
            subprocess.run([os.path.join(self.bin, "pg_ctl"), "-D", os.path.join(self.dir, "d"), "-m", "immediate",
                            "stop"], capture_output=True)
            shutil.rmtree(self.dir, ignore_errors=True)
            self.dir = None

    def session(self):
        with self._lock:
            db = f"w{self._n}"
            self._n += 1
        rc, _, err = self._psql("postgres", f"CREATE DATABASE {db};")
        if rc != 0:
            raise EngineError(f"CREATE DATABASE: {first_line(err)}")
        return Session(self, db)

    def describe(self):
        return {"engine": "postgres", "version": self.version,
                "settings": {"locale": "C", "encoding": "UTF8", "TimeZone": "UTC",
                             "statement_timeout_s": self.timeout, "clock": "not pinned"}}

    def _psql(self, db, script, stop=True):
        args = [os.path.join(self.bin, "psql"), "-h", self.sock, "-U", "postgres", "-X", "-q", "-A", "-t",
                "-F", FIELD, "-R", RECORD, "-P", "null=" + NULL, "-v", "VERBOSITY=verbose", "-d", db]
        if stop:
            args += ["-v", "ON_ERROR_STOP=1"]
        p = subprocess.run(args, input=script, capture_output=True, encoding="utf-8", errors="replace",
                           timeout=self.timeout * 4 + 30)
        return p.returncode, p.stdout, p.stderr


def _error(stderr):
    for line in stderr.splitlines():
        m = ERROR.search(line)
        if m:
            return m.group(1), m.group(2).strip()
    return "", first_line(stderr)


def _records(text):
    """The rows psql printed for one result: none at all for no row, else records ended by a newline."""
    if text == "":
        return ()
    if text.endswith("\n"):
        text = text[:-1]
    return tuple(text.split(RECORD))


class Session:
    def __init__(self, engine, db):
        self.engine, self.db = engine, db

    def _head(self):
        return ("BEGIN;\nSET TIME ZONE 'UTC';\n"
                f"SET statement_timeout = {int(self.engine.timeout * 1000)};\n")

    def evaluate(self, case, inserts):
        mark = "\x1d" + secrets.token_hex(6) + ":"
        echo = lambda name: f"\\echo {mark}{name}\n"   # noqa: E731
        a, b = case.queries
        script = (self._head() + "SET session_replication_role = replica;\n"
                  + "".join(s + ";\n" for s in case.schema) + echo("schema")
                  + "".join(s + ";\n" for s in inserts) + echo("loaded")
                  + REFERENCES + echo("references")
                  + a + ";\n" + echo("q1") + b + ";\n" + echo("q2")
                  + a + "\n\\gdesc\n" + echo("d1") + b + "\n\\gdesc\n" + echo("d2")
                  + compare_sql(a, b) + "\n" + echo("end") + "ROLLBACK;\n")
        try:
            rc, out, err = self.engine._psql(self.db, script)
        except subprocess.TimeoutExpired:
            return Evaluation("query", error="no answer within the time limit")
        parts, prev = {}, 0
        for m in re.finditer(re.escape(mark) + r"([a-z0-9]+)\n", out):
            parts[m.group(1)] = out[prev:m.start()]
            prev = m.end()
        code, message = _error(err)
        if "schema" not in parts:
            return Evaluation("schema", code=code, error=message)
        if "loaded" not in parts:
            return Evaluation("load", code=code, error=message, constraint=code.startswith("23"))
        if "references" not in parts:
            return Evaluation("load", code=code, error="a reference cannot be checked: " + message)
        references = [Reference(f[0], f[1], f[2] == "t", int(f[3]))
                      for f in (r.split(FIELD) for r in _records(parts["references"]))]
        for i, name in ((1, "q1"), (2, "q2")):
            if name not in parts:
                return Evaluation("query", code=code, error=message, which=i, references=references)
        if "d2" not in parts:
            return Evaluation("query", code=code, error=message, references=references)
        ev = Evaluation("done", references=references, rows=(_records(parts["q1"]), _records(parts["q2"])))
        n1, n2 = len(_records(parts["d1"])), len(_records(parts["d2"]))
        if n1 != n2:
            ev.comparison, ev.detail = "columns", f"results of {n1} and {n2} columns"
        elif "end" not in parts:
            if not code.startswith("42"):   # not about the columns' types: a timeout, say
                return Evaluation("query", code=code, error="comparing the results: " + message, references=references)
            ev.comparison, ev.code, ev.error = "incomparable", code, message
        else:
            only = _records(parts["end"])[0].split(FIELD)
            if int(only[2]) or int(only[3]):
                ev.comparison, ev.detail = "differ", f"{only[2]} and {only[3]} unmatched"
            else:
                ev.comparison = "equal"
        return ev

    def accepts(self, case):
        mark = "\x1d" + secrets.token_hex(6) + ":"
        script = self._head() + "".join(s + ";\n" for s in case.schema) + f"\\echo {mark}schema\n"
        script += "\\set ON_ERROR_STOP off\nSAVEPOINT bench_pair;\n"
        for i, q in enumerate(case.queries, 1):
            script += (f"\\o /dev/null\n{q};\n\\o\n\\echo {mark}q{i} :SQLSTATE\n"
                       "ROLLBACK TO SAVEPOINT bench_pair;\n")
        script += "ROLLBACK;\n"
        try:
            rc, out, err = self.engine._psql(self.db, script)
        except subprocess.TimeoutExpired:
            return {"accepts": False, "schema": None,
                    "queries": [{"code": "", "error": "no answer within the time limit"}] * 2}
        errors = [m for m in (ERROR.search(l) for l in err.splitlines()) if m]
        if mark + "schema\n" not in out:
            code, message = _error(err)
            return {"accepts": False, "schema": {"code": code, "error": message}, "queries": [None, None]}
        queries = []
        for i in (1, 2):
            m = re.search(re.escape(mark) + f"q{i} ([0-9A-Z]{{5}})\n", out)
            state = m.group(1) if m else "?????"
            if state == "00000":
                queries.append(None)
            else:
                e = errors.pop(0) if errors else None
                queries.append({"code": state, "error": e.group(2).strip() if e else ""})
        return {"accepts": queries == [None, None], "schema": None, "queries": queries}
