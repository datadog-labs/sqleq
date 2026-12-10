#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Write one of three benchmark sets SQLution ships, beyond VeriEQL's, as files sqleq-check reads.

    python3 -I make_cases_sqlution.py spider        # into $CASES_ROOT/spider/
    python3 -I make_cases_sqlution.py sparksql      # and sparksql_eq

The input is SQLution's checkout ($SQLUTION_DIR, which setup.sh clones at the commit pinned below).
It is only read, each input file checked against its digest: nothing is downloaded, and nothing of
it is committed. The output has make_cases.py's layout, so the runners read it as they are:

    cases/all/<id>.sql   the schema, then the two queries, one line each
    manifest.jsonl       a line a pair: its case, id, label, and what the schema dropped
    SET.out              the same pairs as VeriEQL's JSON lines (schema, constraint, pair): Polygon's
                         and VeriEQL's input
    left_out.json        the ids of the pairs left out, and why

| set         | pairs | what                                                             | label |
|-------------|-------|------------------------------------------------------------------|-------|
| spider      |   908 | Spider dev: the gold query, then DAIL-SQL's prediction            | none  |
| sparksql    |   127 | SQLSolver's Spark SQL pairs: an original, then SQLution's mutant  | NEQ   |
| sparksql_eq |   127 | SQLSolver's Spark SQL pairs as SQLSolver has them                 | EQ    |

Spider has 1,034 pairs. The 126 whose two queries are the same text (up to surrounding spaces and a
final semicolon) are left out: every solver proves them. The 37 that SQLution's paper leaves out as
ambiguous are kept, and marked. `sparksql` is the file SQLution's paper runs (queries.sql.pre_tmo).
A label is the source's claim, not this package's truth: compare.py decides by counterexamples on
Postgres and by proofs, and checks the labels against that apart.

The queries are copied as SQLution has them (SQLite's, Spark's and MySQL's dialects in places), so
what Postgres does not read is the frontend's to refuse. One exception: Spider is SQLite's, where a
name is case-insensitive, quoted or not. So a quoted name of one of the schema's tables or columns
is written in lower case: "year" in the case file for `"YEAR"`, and `year` in SET.out, whose
readers take double quotes for a string.

A made-up pair, as written:

    -- SQLution's spider pair 7, database shop_1.
    -- Spider dev's gold query, then DAIL-SQL's prediction. No label.

    create table "shop" (
      "id" INTEGER NOT NULL,
      "city" VARCHAR,
      PRIMARY KEY ("id")
    );
    SELECT count(*) FROM shop WHERE city = 'Oslo';
    SELECT count(id) FROM shop WHERE city = 'Oslo';

How SQLution's DDL is written:

| SQLution                                   | here                                           |
|--------------------------------------------|------------------------------------------------|
| INT, INTEGER, TINYINT                      | INTEGER                                        |
| TEXT, VARCHAR(n)                           | VARCHAR                                        |
| BOOLEAN                                    | BOOLEAN                                        |
| PRIMARY KEY; UNIQUE, CREATE UNIQUE INDEX   | PRIMARY KEY, its columns NOT NULL; UNIQUE      |
| NOT NULL                                   | NOT NULL                                       |
| a reference to a key of the same types     | FOREIGN KEY; the child stays nullable          |
| a reference to no key, or across types     | dropped, and the case file says so             |

VeriEQL reads a reference as an equality, false on NULL, and has no key but `primary` (distinct and
NOT NULL). So SET.out is stronger than the case file in two ways: a FOREIGN KEY's child, and a
UNIQUE's columns, may be NULL here, to VeriEQL and Polygon never. Their counterexamples therefore
keep every constraint of the case file. The replay (bench/compare/validate.py) is under the case
file's schema, never SET.out's.
"""

import argparse
import ast
import collections
import glob
import hashlib
import importlib.util
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))   # the sqleq checkout
COMMIT = "504c0b8a951435c94512b0b7fc9e3547910c6743"

_spec = importlib.util.spec_from_file_location("make_cases", os.path.join(HERE, "make_cases.py"))
mc = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(mc)
ident, statement = mc.ident, mc.statement

SPARK = "sqlution/sqlsolver_data/sparksql/benchmark/"
# set -> (input files under $SQLUTION_DIR (a glob for a directory), sha256 of them all, see digest())
INPUTS = {
    "spider": (["sqlution/sqlsolver_data/spider/query0.sql", "sqlution/sqlsolver_data/spider/query1.sql",
                "sqlution/sqlsolver_data/spider/db_ids.txt", "sqlution/sqlsolver_data/spider/schemas/*.sql",
                "scripts/benchmark_case_ids.py"],
               "d75e83eff9f727082450411a5eee86e6e2fe1ddd34300a8ee0c4b044283bd846"),
    "sparksql": ([SPARK + "schema.sql", SPARK + "queries.sql.pre_tmo", "scripts/benchmark_case_ids.py"],
                 "8f557d541cb89af1a1eeae1bd99a35656ccf8058b9e8d8bce49ffc3c6dfc12ed"),
    "sparksql_eq": ([SPARK + "schema.sql", SPARK + "sqlsolver-sparksql-benchmark.sql"],
                    "690d67e614e9c123fbd17ee0ee84e0e50c33e20fc050537d7471f59752f40259"),
}
SPARK_LICENSE = ("SQLSolver's Spark SQL pairs are Apache-2.0 (from Apache Spark's tests, Apache-2.0); "
                 "SQLution's mutants are Apache-2.0")
LICENSES = {
    "spider": "Spider's queries and schemas are CC BY-SA 4.0 (https://creativecommons.org/licenses/by-sa/4.0/); "
              "DAIL-SQL's predictions are Apache-2.0",
    "sparksql": SPARK_LICENSE, "sparksql_eq": SPARK_LICENSE,
}
ABOUT = {
    "spider": "Spider dev's gold query, then DAIL-SQL's prediction. No label.",
    "sparksql": "A Spark SQL pair from SQLSolver, then SQLution's mutant of it. Label NEQ, by construction.",
    "sparksql_eq": "Two queries from a test of one of Spark SQL's optimizer rules, as SQLSolver has them. Label EQ.",
}

# (SQL type, as the case file writes it; as SET.out does)
TYPES = [(r"(TINY|SMALL|BIG|MEDIUM)?INT(EGER)?", "INTEGER", "INT"),
         (r"TEXT|N?VARCHAR|N?CHAR(ACTER)?|STRING|CLOB", "VARCHAR", "VARCHAR"),
         (r"REAL|FLOAT|DOUBLE( PRECISION)?|DECIMAL|NUMERIC", "NUMERIC", "NUMERIC"),
         (r"BOOL(EAN)?", "BOOLEAN", "BOOLEAN"),
         (r"DATE", "DATE", "DATE")]
VERIEQL_TYPE = {case: v for _, case, v in TYPES}


def sql_type(t):
    """A source type as the case file's type, or None."""
    base = re.sub(r"\s*\(.*\)$", "", t.strip()).upper()
    for pattern, case, _ in TYPES:
        if re.fullmatch(pattern, base):
            return case
    return None


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def files(src, patterns):
    out = []
    for p in patterns:
        found = sorted(glob.glob(os.path.join(src, p))) if "*" in p else [os.path.join(src, p)]
        if not found or not all(os.path.isfile(f) for f in found):
            sys.exit(f"{src}: no {p}; is SQLUTION_DIR SQLution's checkout at {COMMIT[:7]}?")
        out += found
    return out


def digest(src, patterns):
    """One sha256 over the input files: each one's path under src and its own sha256."""
    h = hashlib.sha256()
    for f in files(src, patterns):
        h.update(f"{os.path.relpath(f, src)}\0{sha256(f)}\n".encode())
    return h.hexdigest()


def check_source(src, set_):
    try:
        head = subprocess.run(["git", "-C", src, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    except OSError:
        head = ""
    if head and head != COMMIT:
        sys.exit(f"{src} is at {head[:7]}, not SQLution {COMMIT[:7]}")
    patterns, want = INPUTS[set_]
    got = digest(src, patterns)
    if got != want:
        sys.exit(f"{src}: the {set_} inputs have sha256 {got}, expected {want}")


def constants(path, *names):
    """Integer sets assigned at the top of a Python file (SQLution's id lists), read without running it."""
    tree = ast.parse(open(path).read())
    out = {}
    for node in tree.body:
        if isinstance(node, ast.Assign) and len(node.targets) == 1 and getattr(node.targets[0], "id", None) in names:
            v = node.value
            if isinstance(v, ast.Call) and v.args:   # frozenset({...})
                v = v.args[0]
            out[node.targets[0].id] = set(ast.literal_eval(v))
    return out


class Schema:
    """Tables, columns and constraints, as SQL states them, and the DDL and VeriEQL JSON of them."""

    def __init__(self):
        self.cols = collections.OrderedDict()   # table -> {column: case type}, both lower case
        self.not_null = collections.defaultdict(set)
        self.keys = collections.defaultdict(list)   # table -> [[cols]], the first the primary key if self.pk[t]
        self.pk = {}
        self.fks = collections.defaultdict(list)    # table -> [([cols], parent, [pcols])]
        self.pending = []                           # references, checked once every table is in
        self.dropped = []

    def table(self, name):
        t = name.lower()
        if t in self.cols:
            self.dropped.append(f"table {name} a second time")
            return None
        self.cols[t] = collections.OrderedDict()
        self.pk[t] = False
        return t

    def column(self, t, name, ty):
        c = name.lower()
        if c in self.cols[t]:
            self.dropped.append(f"column {t}.{name} a second time")
            return None
        case = sql_type(ty) if ty else "INTEGER"
        if case is None:
            self.dropped.append(f"{t}.{c} of type {ty}, read as VARCHAR")
            case = "VARCHAR"
        self.cols[t][c] = case
        return c

    def key(self, t, cols, primary):
        cols = [c.lower() for c in cols]
        missing = [c for c in cols if c not in self.cols[t]]
        if missing:
            self.dropped.append(f"key {t} ({', '.join(cols)}): no column {missing[0]}")
            return
        if any(set(k) == set(cols) for k in self.keys[t]):
            return
        if primary and not self.pk[t]:
            self.keys[t].insert(0, cols)
            self.pk[t] = True
            self.not_null[t].update(cols)
        else:
            self.keys[t].append(cols)
            if primary:   # a second primary key: kept as UNIQUE and NOT NULL
                self.not_null[t].update(cols)

    def reference(self, t, cols, parent, pcols):
        self.pending.append((t, [c.lower() for c in cols], parent.lower(), [c.lower() for c in pcols or []]))

    def resolve(self):
        """The references kept: to a key of the parent, column for column of the same type."""
        for t, cols, p, pcols in self.pending:
            what = f"foreign {t} ({', '.join(cols)}) -> {p} ({', '.join(pcols)})"
            if p not in self.cols:
                self.dropped.append(f"{what}: no table {p}")
                continue
            if not pcols:
                if not self.pk[p]:
                    self.dropped.append(f"{what}: {p} has no primary key")
                    continue
                pcols = self.keys[p][0]
            if len(pcols) != len(cols) or any(c not in self.cols[t] for c in cols) \
                    or any(c not in self.cols[p] for c in pcols):
                self.dropped.append(f"{what}: unknown columns")
                continue
            if not any(set(k) == set(pcols) for k in self.keys[p]):
                self.dropped.append(f"{what}: not a key of {p}")
                continue
            if [self.cols[t][c] for c in cols] != [self.cols[p][c] for c in pcols]:
                self.dropped.append(f"{what}: {'/'.join(self.cols[t][c] for c in cols)} references "
                                    f"{'/'.join(self.cols[p][c] for c in pcols)}")
                continue
            if (cols, p, pcols) not in self.fks[t]:
                self.fks[t].append((cols, p, pcols))
        self.pending = []

    def order(self):
        """Tables, each after the tables it references; a reference that closes a cycle is dropped."""
        order, done, active = [], set(), set()

        def visit(t):
            active.add(t)
            for fk in list(self.fks[t]):
                cols, p, pcols = fk
                if p == t or p in done:
                    continue
                if p in active:
                    self.fks[t].remove(fk)
                    self.dropped.append(f"foreign {t} ({', '.join(cols)}) -> {p}: a cycle of references")
                else:
                    visit(p)
            active.discard(t)
            done.add(t)
            order.append(t)

        for t in self.cols:
            if t not in done:
                visit(t)
        return order

    def ddl(self):
        out = []
        for t in self.order():
            items = [f"{ident(c)} {ty}" + (" NOT NULL" if c in self.not_null[t] else "")
                     for c, ty in self.cols[t].items()]
            for i, k in enumerate(self.keys[t]):
                items.append(("PRIMARY KEY" if i == 0 and self.pk[t] else "UNIQUE") + f" ({', '.join(map(ident, k))})")
            for cols, p, pcols in self.fks[t]:
                items.append(f"FOREIGN KEY ({', '.join(map(ident, cols))}) REFERENCES {ident(p)} "
                             f"({', '.join(map(ident, pcols))})")
            out.append(f"create table {ident(t)} (\n  " + ",\n  ".join(items) + "\n);")
        return "\n".join(out)

    def verieql(self):
        """(schema, constraint, what VeriEQL is told that the case file does not say)"""
        v = lambda t, c: {"value": f"{t.upper()}__{c.upper()}"}
        schema = {t.upper(): {c.upper(): VERIEQL_TYPE[ty] for c, ty in cols.items()} for t, cols in self.cols.items()}
        cons, more = [], []
        for t in self.cols:
            for i, k in enumerate(self.keys[t]):
                # VeriEQL's `primary` is distinct and NOT NULL, its only key: a UNIQUE that may be NULL
                # is told as one too, stronger, so that no counterexample of theirs breaks it
                cons.append({"primary": [v(t, c) for c in k]})
                if not (i == 0 and self.pk[t]) and not all(c in self.not_null[t] for c in k):
                    more.append(f"UNIQUE {t} ({', '.join(k)}) NOT NULL, as VeriEQL reads a key")
            for c in self.cols[t]:
                if c in self.not_null[t]:
                    cons.append({"not_null": v(t, c)})
            for cols, p, pcols in self.fks[t]:
                if len(cols) != 1:
                    more.append(f"foreign {t} ({', '.join(cols)}) not told: VeriEQL's are of one column")
                    continue
                cons.append({"foreign": [v(t, cols[0]), v(p, pcols[0])]})
                if cols[0] not in self.not_null[t]:
                    more.append(f"{t}.{cols[0]} NOT NULL, as VeriEQL reads a reference")
        return schema, cons, more


# ---- reading SQL DDL: SQLution's Spider schemas, the Spark SQL schema, and our own case files

def unquote(name):
    name = name.strip()
    if len(name) >= 2 and (name[0], name[-1]) in (('"', '"'), ("`", "`"), ("[", "]")):
        return name[1:-1]
    return name


def split_top(text, sep):
    """text cut at `sep` outside parentheses and quotes."""
    out, depth, quote, cur = [], 0, None, []
    for ch in text:
        if quote:
            cur.append(ch)
            if ch == quote:
                quote = None
            continue
        if ch in "'\"`":
            quote = ch
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == sep and depth == 0:
            out.append("".join(cur))
            cur = []
        else:
            cur.append(ch)
    out.append("".join(cur))
    return [x.strip() for x in out if x.strip()]


NAME = r'(?:"[^"]+"|`[^`]+`|\[[^\]]+\]|[\w$]+)'


def names(s):
    return [unquote(x) for x in split_top(s, ",")]


def read_ddl(text):
    s = Schema()
    text = re.sub(r"--[^\n]*", "", text)
    for stmt in split_top(text, ";"):
        m = re.match(rf"(?is)create\s+table\s+(?:if\s+not\s+exists\s+)?({NAME})\s*\((.*)\)\s*$", stmt)
        if m:
            t = s.table(unquote(m.group(1)))
            if t is not None:
                for item in split_top(m.group(2), ","):
                    table_item(s, t, item)
            continue
        m = re.match(rf"(?is)create\s+unique\s+index\s+{NAME}\s+on\s+({NAME})\s*\((.*)\)\s*$", stmt)
        if m and unquote(m.group(1)).lower() in s.cols:
            s.key(unquote(m.group(1)).lower(), names(m.group(2)), False)
            continue
        s.dropped.append("a statement other than CREATE TABLE: " + " ".join(stmt.split()[:3]))
    s.resolve()
    return s


def table_item(s, t, item):
    m = re.match(r"(?is)constraint\s+" + NAME + r"\s+(.*)$", item)
    if m:
        item = m.group(1)
    m = re.match(r"(?is)(primary\s+key|unique)\s*\((.*)\)\s*$", item)
    if m:
        s.key(t, names(m.group(2)), m.group(1).lower().startswith("primary"))
        return
    m = re.match(rf"(?is)foreign\s+key\s*\((.*?)\)\s*references\s+({NAME})\s*(?:\((.*?)\))?(.*)$", item)
    if m:
        s.reference(t, names(m.group(1)), unquote(m.group(2)), names(m.group(3)) if m.group(3) else [])
        return
    if re.match(r"(?is)check\b", item):
        s.dropped.append(f"CHECK on {t}")
        return
    m = re.match(rf"(?is)({NAME})\s*(.*)$", item)
    if not m:
        s.dropped.append(f"an item of {t} it cannot read: " + " ".join(item.split()[:2]))
        return
    col, rest = unquote(m.group(1)), m.group(2)
    tm = re.match(r"(?is)([a-z]+(?:\s+precision)?(?:\s*\([\d\s,]*\))?)\s*(.*)$", rest)
    if tm and not re.match(r"(?i)(not|null|primary|unique|references|default|check)\b", rest):
        ty, rest = tm.group(1), tm.group(2)
    else:
        ty = ""
    c = s.column(t, col, ty)
    if c is None:
        return
    low = " " + " ".join(rest.lower().split()) + " "
    if " not null " in low:
        s.not_null[t].add(c)
    if " primary key " in low:
        s.key(t, [c], True)
    elif " unique " in low:
        s.key(t, [c], False)
    r = re.search(rf"(?is)references\s+({NAME})\s*(?:\((.*?)\))?", rest)
    if r:
        s.reference(t, [c], unquote(r.group(1)), names(r.group(2)) if r.group(2) else [])
    if re.search(r"(?i)\bcheck\s*\(", rest):
        s.dropped.append(f"CHECK on {t}.{c}")


def read_case(path):
    """A case file this script wrote, as (Schema, [q1, q2]): witnesses.py types a cvc5 model's values by it."""
    body = [l for l in open(path).read().split("\n") if l.strip() and not l.startswith("--")]
    return read_ddl("\n".join(body[:-2])), [q.rstrip(";") for q in body[-2:]]


# ---- the sets: each yields (id, schema, [q1, q2], label, manifest fields)

def lines(path):
    """A file's lines, without the empty last one a trailing newline leaves."""
    out = open(path).read().split("\n")
    while out and not out[-1].strip():
        out.pop()
    return out


def spider(src):
    d = os.path.join(src, "sqlution/sqlsolver_data/spider")
    q0, q1, db = lines(f"{d}/query0.sql"), lines(f"{d}/query1.sql"), lines(f"{d}/db_ids.txt")
    assert len(q0) == len(q1) == len(db) == 1034, (len(q0), len(q1), len(db))
    ex = constants(os.path.join(src, "scripts/benchmark_case_ids.py"), "SPIDER_EXCLUDED")["SPIDER_EXCLUDED"]
    cache = {}
    for i in range(len(q0)):
        name = db[i].strip()
        if name not in cache:
            cache[name] = open(f"{d}/schemas/{name}.sql").read()
        extra = {"db": name}
        if i in ex:
            extra["sqlution_excluded"] = "ambiguous SQL semantics (SQLution's SPIDER_EXCLUDED)"
        yield i, read_ddl(cache[name]), [q0[i], q1[i]], None, extra


def spark(file, label):
    def gen(src):
        schema = open(os.path.join(src, SPARK, "schema.sql")).read()
        q = lines(os.path.join(src, SPARK, file))
        assert len(q) == 254, len(q)
        ex = constants(os.path.join(src, "scripts/benchmark_case_ids.py"), "SPARKSQL_EXCLUDED")["SPARKSQL_EXCLUDED"] \
            if file == "queries.sql.pre_tmo" else set()
        for i in range(len(q) // 2):
            extra = {"sqlution_excluded": "a window function (SQLution's SPARKSQL_EXCLUDED)"} if i in ex else {}
            yield i, read_ddl(schema), [q[2 * i], q[2 * i + 1]], label, extra
    return gen


SETS = {"spider": spider, "sparksql": spark("queries.sql.pre_tmo", "NEQ"),
        "sparksql_eq": spark("sqlsolver-sparksql-benchmark.sql", "EQ")}
SQLITE = {"spider"}   # sets whose names are case-insensitive, quoted or not
SAME_TEXT = {"spider"}   # sets whose pairs of one text are left out
QUOTED = re.compile(r"'(?:[^']|'')*'|\"([^\"]*)\"|`([^`]*)`")


def one_line(q):
    return " ".join(q.split()) if "\n" in q else q.strip()


def same_text(a, b):
    return a.strip().rstrip(";").strip() == b.strip().rstrip(";").strip()


def requote(q, known, mark):
    """q with each quoted name in `known` (lower case) quoted with `mark` in lower case; and the count."""
    n = 0

    def one(m):
        nonlocal n
        name = m.group(1) if m.group(1) is not None else m.group(2)
        if name is None or name.lower() not in known:
            return m.group(0)
        new = mark + name.lower() + mark
        n += new != m.group(0)
        return new

    return QUOTED.sub(one, q), n


def write(set_, src, out):
    cases = os.path.join(out, "cases", "all")
    os.makedirs(cases, exist_ok=True)
    n, dropped, labels, left_out = 0, collections.Counter(), collections.Counter(), []
    with open(os.path.join(out, "manifest.jsonl"), "w") as man, open(os.path.join(out, f"{set_}.out"), "w") as vq:
        for i, schema, pair, label, extra in SETS[set_](src):
            if set_ in SAME_TEXT and same_text(*pair):
                left_out.append(i)
                continue
            pair = vpair = [one_line(q) for q in pair]
            if set_ in SQLITE:
                known = set(schema.cols) | {c for cols in schema.cols.values() for c in cols}
                pg = [requote(q, known, '"') for q in pair]
                pair, vpair = [q for q, _ in pg], [requote(q, known, "`")[0] for q in vpair]
                if sum(k for _, k in pg):
                    extra["requoted"] = sum(k for _, k in pg)
            vs, vc, more = schema.verieql()
            vline = {"index": i, "benchmark": f"sqlution-{set_}", "name": extra.get("db", set_),
                     "schema": vs, "constraint": vc, "pair": vpair}
            where = f", database {extra['db']}" if "db" in extra else ""
            head = [f"-- SQLution's {set_} pair {i}{where}.", f"-- {ABOUT[set_]}"]
            if extra.get("sqlution_excluded"):
                head.append(f"-- SQLution's paper leaves it out: {extra['sqlution_excluded']}.")
            if extra.get("requoted"):
                head.append(f"-- Quoted names written in lower case, as SQLite reads them: {extra['requoted']}.")
            if schema.dropped:
                head.append("-- Constraints the source states that this schema does not:")
                head += [f"--   {x}" for x in schema.dropped]
            body = "\n".join(head) + "\n\n" + schema.ddl() + "\n" + "\n".join(statement(q) for q in pair) + "\n"
            rel = f"all/{i:05d}.sql"
            with open(os.path.join(out, "cases", rel), "w") as f:
                f.write(body)
            entry = {"index": i, "problem": "all", "case": rel, "label": label, **extra,
                     "dropped": schema.dropped, "verieql_differs": more}
            man.write(json.dumps(entry) + "\n")
            vq.write(json.dumps(vline) + "\n")
            n += 1
            dropped.update(x.split(" ")[0] for x in schema.dropped)
            labels[label or "none"] += 1
    why = "the two queries are the same text, up to surrounding spaces and a final semicolon"
    with open(os.path.join(out, "left_out.json"), "w") as f:
        json.dump({"same_text": {"why": why, "ids": left_out}}, f)
    print(f"wrote {n} pairs under {cases} (labels: {dict(labels)})"
          + (f"; left out {len(left_out)}: {why}" if left_out else ""), file=sys.stderr)
    if dropped:
        print("dropped constraints: " + ", ".join(f"{k} {v}" for k, v in dropped.most_common()), file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("set", choices=sorted(SETS))
    ap.add_argument("--out", help="where cases/, manifest.jsonl and SET.out go (default: $CASES_ROOT/SET)")
    ap.add_argument("--digest", action="store_true", help="print the inputs' digest and stop")
    args = ap.parse_args()
    src = os.environ.get("SQLUTION_DIR") or os.path.join(ROOT, "target", "verieql-comparison", "tools", "SQLution")
    if args.digest:
        print(digest(src, INPUTS[args.set][0]))
        return
    check_source(src, args.set)
    print(f"reading {args.set} from SQLution {COMMIT[:7]} at {src}", file=sys.stderr)
    print(LICENSES[args.set] + ". Nothing of it is committed; the cases go under target/ only.", file=sys.stderr)
    out = args.out or os.path.join(os.environ.get("CASES_ROOT", os.path.join(ROOT, "target", "verieql")), args.set)
    write(args.set, src, out)


if __name__ == "__main__":
    main()
