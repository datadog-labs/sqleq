# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""MySQL 8.4, on a server that is already up, through its own `mysql` client.

    BENCH_MYSQL_CLIENT='docker exec -i -e MYSQL_PWD=… a-container mysql -uroot'   # the whole command, or
    SQLEQ_MYSQL_URL=mysql://user:password@host:port                              # a `mysql` on PATH

    engine = Engine().start()        # refuses a server that is not 8.4, or that folds table names
    session = engine.session()       # a database of its own, `bench_cmp_<pid>_<n>`, dropped at stop()

The claim is the one `sqleq-fuzz --engine mysql` makes (docs/fuzz.md): MySQL 8.4, its default
`sql_mode`, the collation `utf8mb4_0900_bin`, UTC, and a clock held at 2020-01-02 12:00:00. Every
setting a statement's meaning rests on is set in each script, whatever the server was started with.

MySQL commits at each DDL statement, so an evaluation drops and creates its database, and MySQL
has no deferred FOREIGN KEY, so rows go in with the checks off and each reference is counted by a
query afterwards. Two results are compared by MySQL: `(A) EXCEPT ALL (B)` and the reverse.

**The server is someone's.** Point this at one that is yours to lose. Only `CREATE TABLE`,
`CREATE INDEX`, `ALTER TABLE` and `DROP TABLE` are sent as a schema, only single `INSERT`s as rows,
and a query that writes a file is not sent. That is a guard against a mistake, not against a
hostile benchmark.
"""
import os
import re
import secrets
import shlex
import shutil
import subprocess
import threading
import urllib.parse

from .. import sqltext
from .base import EngineError, Evaluation, Reference, first_line

ERROR = re.compile(r"ERROR (\d+) \(([0-9A-Z]{5})\)(?: at line \d+)?: (.*)")
CONSTRAINT_CODES = {"1048", "1062", "1364", "1452", "3819"}   # NULL, duplicate, no default, reference, CHECK
COLUMNS_CODE = "1222"   # the two SELECTs of a set operation have different numbers of columns
TIMEOUT_CODE = "3024"   # a SELECT ran past max_execution_time
CLOCK = 1577966400      # 2020-01-02 12:00:00 UTC, the middle instant of sqleq-fuzz's three

PINNED = (
    ("sql_mode", "'ONLY_FULL_GROUP_BY,STRICT_TRANS_TABLES,NO_ZERO_IN_DATE,NO_ZERO_DATE,"
                 "ERROR_FOR_DIVISION_BY_ZERO,NO_ENGINE_SUBSTITUTION'"),
    ("time_zone", "'+00:00'"),
    ("div_precision_increment", "4"),
    ("group_concat_max_len", "1024"),
    ("default_week_format", "0"),
    ("lc_time_names", "'en_US'"),
    ("sql_auto_is_null", "0"),
    ("sql_select_limit", "18446744073709551615"),
    ("max_sort_length", "1024"),
    ("windowing_use_high_precision", "1"),
    ("block_encryption_mode", "'aes-128-ecb'"),
    ("default_storage_engine", "InnoDB"),
)
SCHEMA_STATEMENTS = (["create", "table"], ["create", "index"], ["create", "unique"], ["alter", "table"],
                     ["drop", "table"])
WRITES_A_FILE = re.compile(r"\binto\s+(outfile|dumpfile)\b", re.I)


def quote(name):
    return "`" + name.replace("`", "``") + "`"


def client():
    """(argv, environment) of the `mysql` client, from $BENCH_MYSQL_CLIENT or $SQLEQ_MYSQL_URL."""
    cmd = os.environ.get("BENCH_MYSQL_CLIENT")
    if cmd:
        return shlex.split(cmd), None
    url = os.environ.get("SQLEQ_MYSQL_URL")
    if not url:
        raise EngineError("no MySQL named: set BENCH_MYSQL_CLIENT to a mysql client's command line, "
                          "or SQLEQ_MYSQL_URL to mysql://user:password@host:port")
    u = urllib.parse.urlsplit(url)
    if u.scheme != "mysql" or not u.hostname:
        raise EngineError("SQLEQ_MYSQL_URL is not mysql://user:password@host:port")
    if not shutil.which("mysql"):
        raise EngineError("SQLEQ_MYSQL_URL is set, and there is no mysql client on PATH")
    argv = ["mysql", "--protocol=TCP", "-h", u.hostname, "-P", str(u.port or 3306), "-u", urllib.parse.unquote(u.username or "root")]
    env = dict(os.environ, MYSQL_PWD=urllib.parse.unquote(u.password or ""))
    return argv, env


class Engine:
    name = "mysql"

    def __init__(self, timeout=60.0, any_version=False, **_):
        self.timeout = timeout
        self.any_version = any_version
        self.argv = self.env = self.version = None
        self._n = 0
        self._lock = threading.Lock()
        self._databases = []

    def start(self):
        self.argv, self.env = client()
        try:
            rc, out, err = self.run("SELECT VERSION(), @@lower_case_table_names;\n")
        except (OSError, subprocess.TimeoutExpired) as e:
            raise EngineError(f"the mysql client does not run: {e}") from None
        if rc != 0 or not out.strip():
            raise EngineError(f"MySQL does not answer: {_error(err)[2] or first_line(err)}")
        self.version, folds = out.strip().split("\t")[:2]
        if not self.any_version and (not self.version.startswith("8.4.") or folds != "0"):
            raise EngineError(f"MySQL {self.version}, lower_case_table_names = {folds}: the comparison is about "
                              "MySQL 8.4 with table names held as written")
        return self

    def stop(self):
        if self._databases:
            self.run("".join(f"DROP DATABASE IF EXISTS {quote(d)};\n" for d in self._databases))
            self._databases = []

    def session(self):
        with self._lock:
            db = f"bench_cmp_{os.getpid()}_{self._n}"
            self._n += 1
            self._databases.append(db)
        return Session(self, db)

    def describe(self):
        return {"engine": "mysql", "version": self.version,
                "settings": dict(PINNED, names="utf8mb4 COLLATE utf8mb4_0900_bin", timestamp=str(CLOCK),
                                 max_execution_time_s=self.timeout)}

    def run(self, script):
        p = subprocess.run(self.argv + ["--batch", "--skip-column-names", "--default-character-set=utf8mb4"],
                           input=script, capture_output=True, encoding="utf-8", errors="replace", env=self.env,
                           timeout=self.timeout * 4 + 30)
        return p.returncode, p.stdout, p.stderr

    def session_sql(self):
        return ("SET NAMES utf8mb4 COLLATE utf8mb4_0900_bin;\nSET SESSION "
                + ", ".join(f"{k} = {v}" for k, v in PINNED)
                + f", max_execution_time = {int(self.timeout * 1000)}, timestamp = {CLOCK};\n")


def _error(stderr):
    """(code, sqlstate, message) of the first error the client printed."""
    for line in stderr.splitlines():
        m = ERROR.search(line)
        if m:
            return m.group(1), m.group(2), m.group(3).strip()
    lines = [l for l in stderr.splitlines() if l.strip() and "Using a password" not in l]
    return "", "", (lines[0].strip() if lines else "")


def _split(out, mark):
    """{stage: the lines printed before its marker}, for each marker reached."""
    parts, cur = {}, []
    for line in out.split("\n"):
        if line.startswith(mark):
            parts[line[len(mark):]] = cur
            cur = []
        else:
            cur.append(line)
    return parts


class Session:
    def __init__(self, engine, db):
        self.engine, self.db = engine, db
        self._described = {}

    def _fresh(self):
        d = quote(self.db)
        return (self.engine.session_sql() + f"DROP DATABASE IF EXISTS {d};\nCREATE DATABASE {d} CHARACTER SET utf8mb4 "
                f"COLLATE utf8mb4_0900_bin;\nUSE {d};\nSET foreign_key_checks = 0;\n")

    def _refused(self, case):
        """Why this case is not sent to the server at all, or None."""
        for st in case.schema:
            if sqltext.first_words(st, case.lexer, 2) not in SCHEMA_STATEMENTS:
                return Evaluation("schema", error="not sent: a schema is CREATE TABLE, CREATE INDEX, ALTER TABLE "
                                                  "or DROP TABLE statements")
        for i, q in enumerate(case.queries, 1):
            if WRITES_A_FILE.search(q):
                return Evaluation("query", which=i, error="not sent: the query writes a file")
        return None

    def _references(self, case):
        """The case's FOREIGN KEYs, read from information_schema once: (child, [columns], parent,
        [columns], guarded) each, or an Evaluation saying why the schema does not load."""
        key = (case.path, tuple(case.schema))
        if key in self._described:
            return self._described[key]
        mark = "\x1d" + secrets.token_hex(6) + ":"
        say = lambda name: f"SELECT '{mark}{name}';\n"   # noqa: E731
        script = (self._fresh() + "".join(s + ";\n" for s in case.schema) + say("schema")
                  + "SELECT CONSTRAINT_NAME, TABLE_NAME, COLUMN_NAME, REFERENCED_TABLE_NAME, REFERENCED_COLUMN_NAME "
                    "FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA = DATABASE() "
                    "AND REFERENCED_TABLE_NAME IS NOT NULL ORDER BY TABLE_NAME, CONSTRAINT_NAME, ORDINAL_POSITION;\n"
                  + say("keys")
                  + "SELECT DISTINCT TABLE_NAME FROM information_schema.TABLE_CONSTRAINTS WHERE CONSTRAINT_SCHEMA = "
                    "DATABASE() AND CONSTRAINT_TYPE IN ('CHECK', 'FOREIGN KEY');\n" + say("guarded"))
        try:
            rc, out, err = self.engine.run(script)
        except subprocess.TimeoutExpired:
            return Evaluation("schema", error="no answer within the time limit")
        parts = _split(out, mark)
        code, state, message = _error(err)
        if "schema" not in parts or "guarded" not in parts:
            result = Evaluation("schema", code=code, error=message)
        else:
            guarded = {l for l in parts["guarded"] if l}
            keys = {}
            for line in parts["keys"]:
                if line:
                    name, child, col, parent, pcol = line.split("\t")
                    k = keys.setdefault((child, name), (child, [], parent, []))
                    k[1].append(col)
                    k[3].append(pcol)
            result = [(c, cols, p, pcols, p in guarded) for c, cols, p, pcols in keys.values()]
        self._described[key] = result
        return result

    def evaluate(self, case, inserts):
        refused = self._refused(case)
        if refused:
            return refused
        refs = self._references(case)
        if isinstance(refs, Evaluation):
            return refs
        mark = "\x1d" + secrets.token_hex(6) + ":"
        say = lambda name: f"SELECT '{mark}{name}';\n"   # noqa: E731
        a, b = case.queries
        counts = ""
        for child, cols, parent, pcols, _ in refs:
            present = " AND ".join(f"c.{quote(x)} IS NOT NULL" for x in cols)
            held = " AND ".join(f"p.{quote(y)} = c.{quote(x)}" for x, y in zip(cols, pcols))
            counts += (f"SELECT COUNT(*) FROM {quote(child)} c WHERE {present} AND NOT EXISTS "
                       f"(SELECT 1 FROM {quote(parent)} p WHERE {held});\n")
        script = (self._fresh() + "".join(s + ";\n" for s in case.schema) + say("schema")
                  + "".join(s + ";\n" for s in inserts) + say("loaded")
                  + "SET foreign_key_checks = 1;\n" + counts + say("references")
                  + a + ";\n" + say("q1") + b + ";\n" + say("q2")
                  + f"(\n{a}\n) EXCEPT ALL (\n{b}\n) LIMIT 1;\n" + say("ab")
                  + f"(\n{b}\n) EXCEPT ALL (\n{a}\n) LIMIT 1;\n" + say("end"))
        try:
            rc, out, err = self.engine.run(script)
        except subprocess.TimeoutExpired:
            return Evaluation("query", error="no answer within the time limit")
        if out.endswith("\n"):
            out = out[:-1]
        parts = _split(out, mark)
        code, state, message = _error(err)
        if "schema" not in parts:
            return Evaluation("schema", code=code, error=message)
        if "loaded" not in parts:
            return Evaluation("load", code=code, error=message,
                              constraint=state.startswith("23") or code in CONSTRAINT_CODES)
        if "references" not in parts:
            return Evaluation("load", code=code, error="a reference cannot be checked: " + message)
        orphans = [int(l) for l in parts["references"] if l]
        references = [Reference(c, p, g, n) for (c, _, p, _, g), n in zip(refs, orphans)]
        for i, name in ((1, "q1"), (2, "q2")):
            if name not in parts:
                return Evaluation("query", code=code, error=message, which=i, references=references)
        ev = Evaluation("done", references=references, rows=(tuple(parts["q1"]), tuple(parts["q2"])))
        if "end" not in parts:
            if code == COLUMNS_CODE:
                ev.comparison, ev.detail = "columns", "results of different numbers of columns"
            elif code == TIMEOUT_CODE or not code:
                return Evaluation("query", code=code, error="comparing the results: " + message, references=references)
            else:
                ev.comparison, ev.code, ev.error = "incomparable", code, message
        elif parts["ab"] or parts["end"]:
            ev.comparison = "differ"
        else:
            ev.comparison = "equal"
        return ev

    def accepts(self, case):
        refused = self._refused(case)
        if refused:
            e = {"code": "", "error": refused.error}
            if refused.stage == "schema":
                return {"accepts": False, "schema": e, "queries": [None, None]}
            return {"accepts": False, "schema": None,
                    "queries": [e if refused.which == i else None for i in (1, 2)]}
        mark = "\x1d" + secrets.token_hex(6) + ":"
        say = lambda name: f"SELECT '{mark}{name}';\n"   # noqa: E731
        head = self._fresh() + "".join(s + ";\n" for s in case.schema) + say("schema")

        def run(queries):
            """The error of the first of `queries` that fails, as (stage reached, error or None)."""
            script = head + "".join(q + ";\n" + say(f"q{i}") for i, q in queries)
            try:
                rc, out, err = self.engine.run(script)
            except subprocess.TimeoutExpired:
                return None, {"code": "", "error": "no answer within the time limit"}
            parts = _split(out, mark)
            code, state, message = _error(err)
            return parts, ({"code": code, "error": message} if rc != 0 or code else None)

        parts, error = run(list(enumerate(case.queries, 1)))
        if parts is None:
            return {"accepts": False, "schema": None, "queries": [error, error]}
        if "schema" not in parts:
            return {"accepts": False, "schema": error, "queries": [None, None]}
        if "q1" in parts:   # the first query ran: any error is the second's
            return {"accepts": error is None, "schema": None, "queries": [None, error if "q2" not in parts else None]}
        # the first failed, and the client stopped there: ask about the second alone
        parts2, error2 = run([(2, case.queries[1])])
        second = error2 if parts2 is None or "q2" not in parts2 else None
        return {"accepts": False, "schema": None, "queries": [error, second]}
