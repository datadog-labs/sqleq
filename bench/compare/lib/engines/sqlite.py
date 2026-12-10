# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""SQLite, as Python's own `sqlite3` module links it: a database in memory for each evaluation.

    engine = Engine().start()
    session = engine.session()
    session.evaluate(case, ["INSERT INTO t VALUES (1)"])   # an Evaluation

SQLite has no EXCEPT ALL, so the two results are compared here, as bags of the values SQLite
returns: an integer equals the real of the same value, a text never equals a number, and a NULL
matches a NULL. Its foreign keys are off, as SQLite ships them, and each reference is counted by a
query once the rows are in.
"""
import collections
import re
import sqlite3
import time

from .base import Evaluation, Reference


def quote(name):
    return '"' + name.replace('"', '""') + '"'


class Engine:
    name = "sqlite"

    def __init__(self, timeout=60.0, **_):
        self.timeout = timeout
        self.version = sqlite3.sqlite_version

    def start(self):
        return self

    def stop(self):
        pass

    def session(self):
        return Session(self)

    def describe(self):
        return {"engine": "sqlite", "version": self.version,
                "settings": {"foreign_keys": "off, each reference counted by a query", "database": "in memory"}}


class Session:
    def __init__(self, engine):
        self.engine = engine

    def _open(self):
        con = sqlite3.connect(":memory:")
        deadline = time.monotonic() + self.engine.timeout
        con.set_progress_handler(lambda: 1 if time.monotonic() > deadline else 0, 20000)
        return con

    def evaluate(self, case, inserts):
        con = self._open()
        try:
            try:
                for st in case.schema:
                    con.execute(st)
            except sqlite3.Error as e:
                return Evaluation("schema", error=str(e))
            try:
                for st in inserts:
                    con.execute(st)
            except sqlite3.IntegrityError as e:
                return Evaluation("load", error=str(e), constraint=True)
            except sqlite3.Error as e:
                return Evaluation("load", error=str(e))
            try:
                references = _references(con)
            except sqlite3.Error as e:
                return Evaluation("schema", error=f"a reference cannot be checked: {e}")
            rows, columns = [], []
            for i, q in enumerate(case.queries, 1):
                try:
                    cur = con.execute(q)
                    rows.append(tuple(tuple(r) for r in cur.fetchall()))
                    columns.append(len(cur.description or ()))
                except sqlite3.Error as e:
                    return Evaluation("query", which=i, error=str(e), references=references)
            ev = Evaluation("done", references=references, rows=(rows[0], rows[1]))
            if columns[0] != columns[1]:
                ev.comparison, ev.detail = "columns", f"results of {columns[0]} and {columns[1]} columns"
            elif collections.Counter(rows[0]) == collections.Counter(rows[1]):
                ev.comparison = "equal"
            else:
                ev.comparison = "differ"
            return ev
        finally:
            con.close()

    def accepts(self, case):
        con = self._open()
        try:
            try:
                for st in case.schema:
                    con.execute(st)
            except sqlite3.Error as e:
                return {"accepts": False, "schema": {"code": "", "error": str(e)}, "queries": [None, None]}
            errors = []
            for q in case.queries:
                try:
                    con.execute(q).fetchall()
                    errors.append(None)
                except sqlite3.Error as e:
                    errors.append({"code": "", "error": str(e)})
            return {"accepts": errors == [None, None], "schema": None, "queries": errors}
        finally:
            con.close()


def _references(con):
    tables = {name: sql or "" for name, sql in
              con.execute("SELECT name, sql FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")}
    lower = {name.lower(): name for name in tables}
    keys = {}   # child -> {id: [(seq, parent, from, to)]}
    for t in tables:
        for row in con.execute(f"PRAGMA foreign_key_list({quote(t)})"):
            keys.setdefault(t, {}).setdefault(row[0], []).append((row[1], row[2], row[3], row[4]))

    def guarded(parent):
        name = lower.get(parent.lower())
        return name is not None and (bool(re.search(r"\bCHECK\b", tables[name], re.I)) or bool(keys.get(name)))

    out = []
    for child in sorted(keys):
        for _, cols in sorted(keys[child].items()):
            cols.sort()
            parent = lower.get(cols[0][1].lower())
            here = [c[2] for c in cols]
            there = [c[3] for c in cols]
            present = " AND ".join(f"c.{quote(c)} IS NOT NULL" for c in here)
            if parent is None:   # SQLite lets a table refer to one that does not exist: every row is an orphan
                n = con.execute(f"SELECT count(*) FROM {quote(child)} c WHERE {present}").fetchone()[0]
                out.append(Reference(child, cols[0][1], False, n))
                continue
            if any(c is None for c in there):   # REFERENCES t, with no columns: t's primary key
                there = [r[1] for r in sorted(con.execute(f"PRAGMA table_info({quote(parent)})"), key=lambda r: r[5])
                         if r[5] > 0]
            match = " AND ".join(f"p.{quote(p)} = c.{quote(c)}" for p, c in zip(there, here))
            n = con.execute(f"SELECT count(*) FROM {quote(child)} c WHERE {present} AND NOT EXISTS "
                            f"(SELECT 1 FROM {quote(parent)} p WHERE {match})").fetchone()[0]
            out.append(Reference(child, parent, guarded(parent), n))
    return out
