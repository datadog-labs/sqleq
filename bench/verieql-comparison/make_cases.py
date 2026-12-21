#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Fetch one of VeriEQL's benchmark sets and write each pair as a file sqleq-check reads.

    python3 -I make_cases.py leetcode            # into $CASES_ROOT/leetcode/
    python3 -I make_cases.py calcite             # calcite and literature: cases/all/<index>.sql
    sqleq-check --expect report-only --cvc5 --qed --sqleq-solver --axes frontend,fuzz \\
        --jsonl target/verieql/leetcode/run.jsonl target/verieql/leetcode/cases

The input is `experiments/2025_10_31/SET.out` of https://github.com/VeriEQL/VeriEQL at the
commit pinned below (LeetCode: 23,994 JSON lines; Calcite 397; literature 64), each a pair of queries, the tables they read, the
constraints on those tables, and what VeriEQL answered. VeriEQL's data is licensed CC BY-NC-SA
4.0 (non-commercial use only), so nothing of it is committed here, not even an example: this
script downloads the file, checks its digest, and writes under `target/` only. It reads the file's
JSON and nothing of VeriEQL's code.

Each line becomes `cases/<problem>/<index>.sql`. For a made-up line:

    -- VeriEQL LeetCode pair 0, problem 0.
    -- VeriEQL answered TMO in 600.75s.

    create table "shops" ("id" INTEGER NOT NULL, "city" VARCHAR, PRIMARY KEY ("id"));
    create table "sales" ("id" INTEGER NOT NULL, "shopid" INTEGER NOT NULL, PRIMARY KEY ("id"),
      FOREIGN KEY ("shopid") REFERENCES "shops" ("id"));
    SELECT CITY FROM SHOPS WHERE ID NOT IN (SELECT SHOPID FROM SALES);
    SELECT CITY FROM SHOPS WHERE NOT EXISTS (SELECT 1 FROM SALES WHERE SALES.SHOPID = SHOPS.ID);

The queries are copied as VeriEQL has them (upper-cased, MySQL's dialect), so a MySQL-only
function such as `IFNULL` is the frontend's to refuse. `manifest.jsonl` has one line per pair:
its file, VeriEQL's answer and time, and the constraints that were dropped.

VeriEQL itself is run on its benchmark files (`verieql_run.sh`), every other solver on what is
written here. The two sources hold the same two queries on every line of the three sets but one,
literature's line 11, where the record's first query is not SQL: a `WHERE` reads `FROM`. That
query is written as the benchmark file has it (`CORRECTIONS`), and the pair's file and manifest
line say so. With `--verieql DIR`, VeriEQL's checkout, every pair is checked against the benchmark
file before anything is written, and the script stops at a difference.

How the schema is written:

| VeriEQL                    | here                                                          |
|----------------------------|---------------------------------------------------------------|
| `INT`, `BOOL`, none        | `INTEGER` (VeriEQL reads all three as integers)               |
| `VARCHAR`, `ENUM,a,b`      | `VARCHAR` (VeriEQL does not hold an enum to its values)       |
| `DATE`, `TIME`, `NUMERIC`  | the same                                                      |
| `primary [a, b]`           | `PRIMARY KEY (a, b)`; a table's later ones `UNIQUE`, NOT NULL |
| `foreign [c, p]`           | `c` NOT NULL, and `FOREIGN KEY (c) REFERENCES t (p)` when `p` is a key of `t` |
| `gt [a, 0]`, `in`, `between` | `CHECK (a > 0)` and `a` NOT NULL                            |
| `lt [a, b]`, `neq [a, b]`, one table | `CHECK (a < b)`, `a` and `b` NOT NULL                 |
| `imply`, `inc`, `consec`   | dropped: no `CREATE TABLE` states them                        |

A set that MySQL judges (`suite_engine.py`: LeetCode) is written a second time, `cases-mysql/`, for
sqleq's MySQL mode and for the replay on MySQL: the same pairs under the same paths, the same
constraints stated and dropped, and only the spelling changed.

| in `cases/`                 | in `cases-mysql/`                                                  |
|-----------------------------|--------------------------------------------------------------------|
| no dialect line             | `-- dialect: mysql`, the header sqleq-check reads                  |
| `"shops"`, in lower case    | `` `SHOPS` ``, in VeriEQL's upper case, as the queries spell it: MySQL holds a table's name to the letter |
| `INTEGER`, `VARCHAR`        | `INT`, `VARCHAR(255)`: MySQL wants a length                        |
| `NUMERIC`                   | `DECIMAL(30,10)`: MySQL's bare NUMERIC is DECIMAL(10,0), which rounds every value to an integer |

`digests.json` has a SHA-256 over each rendering's files, so two runs can tell that they read the
same pairs.

The NOT NULLs are VeriEQL's: it reads every comparison, a reference included, as false on NULL.
VeriEQL compares two columns over every pair of rows of the table; a `CHECK` compares them within
a row, which is weaker. Every constraint written here is one VeriEQL also assumes, so a proof here
holds under VeriEQL's constraints too; a counterexample here may break one that was dropped or
weakened, which `manifest.jsonl` records.
"""

import argparse
import collections
import hashlib
import json
import os
import re
import sys
import urllib.request

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import suite_engine   # noqa: E402

COMMIT = "493cbb81000205e33b0623cfd1c39106fa035fae"
DIGESTS = {"leetcode": "3a0f67ed9225ea0f6455f8a455f799c21dde6693c1caa03d32bc602fb6ee56c6",
           "calcite": "55808f33238d7b9ec6387d6e537418a00fa26d51cda2b34a883ec28964209f7c",
           "literature": "d97935d48f89b070fadb6678b349f950e6e2b81616c461bc18388d4e5f22191f"}
# The file VeriEQL is run on, in its checkout; and where the record's text is not that file's:
# (set, index) -> (which query, the SHA-256 of the record's text, the character a word starts at,
# the word, the word the benchmark file has there, the SHA-256 of the benchmark file's text).
# Digests and a position, since nothing of VeriEQL's text is committed here.
BENCHMARKS = {"leetcode": "benchmarks/leetcode/leetcode.jsonlines",
              "calcite": "benchmarks/calcite/calcite2.jsonlines",
              "literature": "benchmarks/literature/literature-rewrite.jsonlines"}
CORRECTIONS = {("literature", 11): (0, "f693fa16848a2068301843d2d8dc579a7f94f27866ba127a85e9f51156df92dc", 69, "FROM", "WHERE",
                                    "c2b57908985eebe8183e9266c4f758c2c2883c79fcce836ddcbe7778015b1bb8")}
SET = "leetcode"   # set by main()
PATH = URL = SHA256 = None


def choose(set_):
    global SET, PATH, URL, SHA256
    SET, SHA256 = set_, DIGESTS[set_]
    PATH = f"experiments/2025_10_31/{set_}.out"
    URL = f"https://raw.githubusercontent.com/VeriEQL/VeriEQL/{COMMIT}/{PATH}"
    if set_ != "leetcode":  # Calcite and literature have BOOLEAN columns
        TYPES["BOOLEAN"] = "BOOLEAN"

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))  # the sqleq checkout

TYPES = {"INT": "INTEGER", "BOOL": "INTEGER", "NONE": "INTEGER", "VARCHAR": "VARCHAR",
         "DATE": "DATE", "TIME": "TIME", "NUMERIC": "NUMERIC"}
MYSQL_TYPES = {"INTEGER": "INT", "VARCHAR": "VARCHAR(255)", "NUMERIC": "DECIMAL(30,10)", "DATE": "DATE",
               "TIME": "TIME", "BOOLEAN": "BOOLEAN"}
COMPARE = {"gt": ">", "gte": ">=", "lt": "<", "lte": "<=", "neq": "<>"}


class Dropped(Exception):
    """A constraint no CREATE TABLE of these tables can state; the message says which."""


def fetch(dest):
    """The input file at `dest`, downloaded first unless a copy with the right digest is there."""
    if not os.path.exists(dest) or sha256(dest) != SHA256:
        os.makedirs(os.path.dirname(dest), exist_ok=True)
        print(f"fetching {URL}", file=sys.stderr)
        print("VeriEQL's data is licensed CC BY-NC-SA 4.0, non-commercial use only: "
              "https://creativecommons.org/licenses/by-nc-sa/4.0/", file=sys.stderr)
        with urllib.request.urlopen(URL) as r, open(dest + ".part", "wb") as f:
            f.write(r.read())
        os.replace(dest + ".part", dest)
    got = sha256(dest)
    if got != SHA256:
        sys.exit(f"{dest}: sha256 {got}, expected {SHA256}")
    return dest


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def ident(name):
    """A table or column name, quoted in the lower case an unquoted name in the queries folds to."""
    return '"' + name.lower().replace('"', '""') + '"'


def ident_mysql(name):
    """A table or column name for MySQL: in backticks, in VeriEQL's upper case, as the queries spell it."""
    return "`" + name.replace("`", "``") + "`"


def column(ref):
    """`{"value": "T__C"}` as (table, column), in VeriEQL's upper case."""
    if not (isinstance(ref, dict) and set(ref) == {"value"} and isinstance(ref["value"], str)):
        raise Dropped(f"operand {json.dumps(ref)}")
    table, sep, col = ref["value"].partition("__")
    if not sep:
        raise Dropped(f"operand {json.dumps(ref)}")
    return table, col


def literal(v):
    """A constant operand as SQL."""
    if isinstance(v, bool):
        raise Dropped(f"constant {json.dumps(v)}")
    if isinstance(v, (int, float)):
        return repr(v)
    if isinstance(v, dict) and len(v) == 1:
        (kind, s), = v.items()
        if isinstance(s, str) and kind == "literal":
            return "'" + s.replace("'", "''") + "'"
        if isinstance(s, str) and kind == "date" and re.fullmatch(r"\d{4}-\d{2}-\d{2}", s):
            return f"DATE '{s}'"
    raise Dropped(f"constant {json.dumps(v)}")


def show(c):
    return json.dumps(c, separators=(",", ":"))


class Schema:
    def __init__(self, tables, spelling="postgres"):
        # how names and types are written: "postgres" (cases/) or "mysql" (cases-mysql/)
        self.spelling = spelling
        self.ident = ident_mysql if spelling == "mysql" else ident
        # VeriEQL's order of tables and columns, which is the order the DDL is written in.
        self.cols = collections.OrderedDict()
        for t, cols in tables.items():
            self.cols[t] = collections.OrderedDict(
                (c, TYPES.get(str(ty).upper(), "VARCHAR" if str(ty).upper().startswith("ENUM") else None))
                for c, ty in cols.items())
        self.not_null = collections.defaultdict(set)
        self.keys = collections.defaultdict(list)       # table -> [cols], first one primary
        self.checks = collections.defaultdict(list)     # table -> [sql]
        self.fks = collections.defaultdict(list)        # table -> [(col, parent, pcol)]
        self.dropped = []

    def type_name(self, ty):
        ty = ty or "INTEGER"
        return MYSQL_TYPES[ty] if self.spelling == "mysql" else ty

    def has(self, table, col):
        return table in self.cols and col in self.cols[table]

    def add(self, c):
        try:
            self._add(c)
        except (Dropped, IndexError, KeyError, TypeError, ValueError) as e:
            kind = next(iter(c), "?") if isinstance(c, dict) else "?"
            self.dropped.append(f"{kind} {show(c)} ({e})")

    def _add(self, c):
        if not (isinstance(c, dict) and len(c) == 1):
            raise Dropped("not one constraint")
        (kind, ops), = c.items()
        if kind in ("imply", "inc", "consec"):
            raise Dropped("no CREATE TABLE states it")
        if kind == "primary":
            cols = [column(o) for o in ops]
            tables = {t for t, _ in cols}
            if len(tables) != 1 or not all(self.has(t, k) for t, k in cols):
                raise Dropped("columns of no one table")
            t = tables.pop()
            key = [k for _, k in cols]
            if key not in self.keys[t]:
                self.keys[t].append(key)
            self.not_null[t].update(key)
            return
        if kind == "not_null" and SET != "leetcode":
            t, a = column(ops)
            if not self.has(t, a):
                raise Dropped("an unknown column")
            self.not_null[t].add(a)
            return
        if kind == "foreign":
            (ct, cc), (pt, pc) = column(ops[0]), column(ops[1])
            if not (self.has(ct, cc) and self.has(pt, pc)):
                raise Dropped("an unknown column")
            # VeriEQL's reference is an equality, which is false on NULL: the child is never NULL,
            # whether or not the reference itself can be stated.
            self.not_null[ct].add(cc)
            if [pc] not in self.keys[pt]:
                raise Dropped(f"{pt}.{pc} is not a key of its own; {ct}.{cc} is still NOT NULL")
            child, parent = self.cols[ct][cc], self.cols[pt][pc]
            if child != parent:
                raise Dropped(f"{child} references {parent}")
            self.fks[ct].append((cc, pt, pc))
            return
        if kind in COMPARE or kind in ("in", "between"):
            t, a = column(ops[0])
            if not self.has(t, a):
                raise Dropped("an unknown column")
            if kind == "in":
                choices = ops[1]
                if not (isinstance(choices, list) and choices):
                    raise Dropped("no choices")
                sql = f"{self.ident(a)} IN ({', '.join(literal(v) for v in choices)})"
                nn = [a]
            elif kind == "between":
                sql = f"{self.ident(a)} BETWEEN {literal(ops[1])} AND {literal(ops[2])}"
                nn = [a]
            elif isinstance(ops[1], dict) and "value" in ops[1]:
                t2, b = column(ops[1])
                if t2 != t or not self.has(t2, b):
                    raise Dropped("columns of two tables")
                sql = f"{self.ident(a)} {COMPARE[kind]} {self.ident(b)}"
                nn = [a, b]
            else:
                sql = f"{self.ident(a)} {COMPARE[kind]} {literal(ops[1])}"
                nn = [a]
            self.checks[t].append(sql)
            self.not_null[t].update(nn)
            return
        raise Dropped(f"unknown kind {kind!r}")

    def ddl(self):
        """CREATE TABLEs, each after the tables it references."""
        order, done, active = [], set(), set()

        def visit(t):
            active.add(t)
            for fk in list(self.fks[t]):
                cc, pt, pc = fk
                if pt == t or pt in done:
                    continue
                if pt in active:
                    self.fks[t].remove(fk)
                    self.dropped.append(f"foreign {t}.{cc} -> {pt}.{pc} (a cycle of references)")
                else:
                    visit(pt)
            active.discard(t)
            done.add(t)
            order.append(t)

        for t in self.cols:
            if t not in done:
                visit(t)
        out, ident = [], self.ident
        for t in order:
            items = [f"{ident(c)} {self.type_name(ty)}" + (" NOT NULL" if c in self.not_null[t] else "")
                     for c, ty in self.cols[t].items()]
            for i, key in enumerate(self.keys[t]):
                items.append(("PRIMARY KEY" if i == 0 else "UNIQUE") + f" ({', '.join(map(ident, key))})")
            for cc, pt, pc in self.fks[t]:
                items.append(f"FOREIGN KEY ({ident(cc)}) REFERENCES {ident(pt)} ({ident(pc)})")
            for sql in self.checks[t]:
                items.append(f"CHECK ({sql})")
            out.append(f"create table {ident(t)} (\n  " + ",\n  ".join(items) + "\n);")
        return "\n".join(out)


def problem(d):
    if SET != "leetcode":
        return "all"
    m = re.search(r"(\d+)\.csv$", d.get("file") or "")
    return m.group(1) if m else "unknown"


def statement(q):
    return q.strip().rstrip(";").rstrip() + ";"


def text_sha256(text):
    return hashlib.sha256(text.encode()).hexdigest()


def corrected(d):
    """(the record's line `d` with its queries as the benchmark file has them, what was changed or None)."""
    fix = CORRECTIONS.get((SET, d.get("index")))
    if not fix:
        return d, None
    i, was, at, old, new, now = fix
    q = d["pair"][i]
    if text_sha256(q) != was or q[at:at + len(old)] != old:
        return d, None   # not the text the correction was written for
    q = q[:at] + new + q[at + len(old):]
    if text_sha256(q) != now:
        sys.exit(f"{SET} pair {d['index']}: the corrected query is not the benchmark file's")
    pair = list(d["pair"])
    pair[i] = q
    return dict(d, pair=pair), (f"query {i + 1}: {old} at character {at} of the record's text is {new}, "
                                f"as VeriEQL's {BENCHMARKS[SET]} has it")


def check(lines, path):
    """Stop unless every line's two queries are the ones of `path`, the file VeriEQL is run on."""
    with open(path) as f:
        bench = [json.loads(l) for l in f if l.strip()]
    differ = [i for i, (d, b) in enumerate(zip(lines, bench))
              if d.get("index") != b.get("index") or corrected(d)[0]["pair"] != b.get("pair")]
    if len(bench) != len(lines):
        sys.exit(f"{path} has {len(bench)} pairs, {SET}.out {len(lines)}")
    if differ:
        sys.exit(f"{path}: {len(differ)} pair(s) with other queries than {SET}.out, at line "
                 + ", ".join(map(str, differ[:20])) + (", ..." if len(differ) > 20 else "")
                 + " (counted from 0): VeriEQL would be run on other text than the case files hold")
    print(f"the queries of all {len(lines)} pairs are the ones of {path}", file=sys.stderr)


def convert(d, spelling="postgres"):
    """The pair file for one line, in one spelling, and its manifest entry."""
    d, fixed = corrected(d)
    schema = Schema(d.get("schema") or {}, spelling)
    # Keys first: a reference is stated only to a key, which VeriEQL may list after it.
    for c in sorted(d.get("constraint") or [], key=lambda c: not (isinstance(c, dict) and "primary" in c)):
        schema.add(c)
    ddl = schema.ddl()
    states = d.get("states") or []
    verdict = states[-1] if states else "none"
    seconds = sum(x for t in d.get("times") or [] if isinstance(t, list) for x in t
                  if isinstance(x, (int, float)))
    head = [f"-- VeriEQL LeetCode pair {d['index']}, problem {problem(d)}." if SET == "leetcode" else
            f"-- VeriEQL pair {d['index']}, {d.get('file')}.",
            f"-- VeriEQL answered {verdict} in {seconds:.2f}s."]
    if spelling == "mysql":
        head.insert(0, "-- dialect: mysql")
    if fixed:
        head.append(f"-- Corrected, {fixed}.")
    if schema.dropped:
        head.append("-- Constraints VeriEQL assumes that this schema does not state:")
        head += [f"--   {x}" for x in schema.dropped]
    body = "\n".join(head) + "\n\n" + ddl + "\n" + "\n".join(statement(q) for q in d["pair"]) + "\n"
    entry = {"index": d["index"], "problem": problem(d), "verieql": verdict,
             "verieql_seconds": round(seconds, 6), "dropped": schema.dropped}
    if fixed:
        entry["corrected"] = fixed
    return body, entry


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("set", choices=sorted(DIGESTS))
    ap.add_argument("--input", help="a local SET.out to read instead of downloading one")
    ap.add_argument("--out", help="where cases/, manifest.jsonl and SET.out go (default: $CASES_ROOT/SET)")
    ap.add_argument("--verieql", metavar="DIR", help="VeriEQL's checkout: first check that every pair's queries "
                    "are the ones of the benchmark file VeriEQL is run on")
    args = ap.parse_args()
    choose(args.set)
    out = args.out or os.path.join(os.environ.get("CASES_ROOT", os.path.join(ROOT, "target", "verieql")), SET)
    args.out = out
    src = args.input or fetch(os.path.join(out, f"{SET}.out"))
    if args.input and sha256(src) != SHA256:
        sys.exit(f"{src} is not {SET}.out at VeriEQL {COMMIT[:7]}")
    with open(src) as f:
        lines = [json.loads(line) for line in f]
    if args.verieql:
        check(lines, os.path.join(args.verieql, BENCHMARKS[SET]))
    cases = os.path.join(args.out, "cases")
    os.makedirs(args.out, exist_ok=True)
    # a set MySQL judges is written in MySQL's spelling too, for sqleq's MySQL mode and the replay
    second = suite_engine.rendering(suite_engine.engine_of(SET))
    spellings = {"cases": "postgres"} | ({second: "mysql"} if second != "cases" else {})
    n, dropped, digests = 0, collections.Counter(), {r: hashlib.sha256() for r in spellings}
    with open(os.path.join(args.out, "manifest.jsonl"), "w") as man:
        for d in lines:
            for rendering, spelling in spellings.items():
                body, e = convert(d, spelling)
                rel = os.path.join(e["problem"], f"{d['index']:05d}.sql")
                os.makedirs(os.path.join(args.out, rendering, e["problem"]), exist_ok=True)
                with open(os.path.join(args.out, rendering, rel), "w") as out:
                    out.write(body)
                digests[rendering].update(f"{rel}\0{body}\0".encode())
                if rendering == "cases":
                    entry = dict(e, case=rel)
            man.write(json.dumps(entry) + "\n")
            n += 1
            dropped.update(x.split(" ")[0] for x in entry["dropped"])
    with open(os.path.join(args.out, "digests.json"), "w") as f:
        json.dump({r: h.hexdigest() for r, h in digests.items()}, f, indent=1)
        f.write("\n")
    print(f"wrote {n} pairs under {cases}" + (f" and under {second}" if second != "cases" else ""), file=sys.stderr)
    if dropped:
        print("dropped constraints: " + ", ".join(f"{k} {v}" for k, v in dropped.most_common()),
              file=sys.stderr)


if __name__ == "__main__":
    main()
