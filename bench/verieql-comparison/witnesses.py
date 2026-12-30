#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""A solver's counterexamples as rows the engine that judges the set can load.

    python3 -I witnesses.py SET KIND SOURCE OUT.jsonl
      SET    calcite | literature | leetcode | spider | sparksql | sparksql_eq
      KIND   verieql  SOURCE is a VeriEQL .out (its NEQ lines carry the counterexample as SQL)
             c | b    SOURCE is a sqleq-check --jsonl run; c takes the cvc5 axis's exact models
                      that bind no parameter, b cvc5-bounded's
             tool     SOURCE is a run_TOOL.sh run: each NEQ line's "cex" is a list of INSERTs

Each output line is one counterexample for `bench/compare/validate.py`, which replays it:

    {"case": "175/00012.sql", "witness": ["INSERT INTO `SHOPS` VALUES (1, NULL)"]}

The rows are written in the spelling of the set's engine (`suite_engine.py`), which is the spelling
of the case files that engine reads:

| source              | for PostgreSQL (`cases/`)            | for MySQL (`cases-mysql/`)                   |
|---------------------|--------------------------------------|----------------------------------------------|
| VeriEQL's INSERTs   | as written (unquoted names fold to the lower case of `cases/`), but a 0 or 1 in a BOOLEAN column is FALSE or TRUE: VeriEQL reads a boolean as an integer | as written: upper case, as `cases-mysql/` has them |
| a tool's INSERTs    | as written: the runners write `"shops"` | `"shops"` becomes `` `SHOPS` ``           |
| a cvc5 model        | `INSERT INTO "shops" VALUES (…)`, a date as day 0 plus its number | `` INSERT INTO `SHOPS` VALUES (…) ``, the same in MySQL's functions |

Nothing is checked here. A row the engine cannot read is the replay's to report (`not-loadable`).
With `$REPLAY_CASES` (a sample's `sample.txt`), only its cases are written.
"""
import importlib.util
import json
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import suite_engine   # noqa: E402

if suite_engine.COMPARE not in sys.path:
    sys.path.insert(0, suite_engine.COMPARE)
from lib import sqltext   # noqa: E402

EPOCH = "1970-01-01"   # day 0 of an exact date literal in sqleq-cvc5


def load(name):
    spec = importlib.util.spec_from_file_location(name, os.path.join(HERE, name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def mysql_names(insert):
    """An INSERT in PostgreSQL's spelling with each "name" as `NAME`: the upper case `cases-mysql/`
    spells its tables and columns in. Text that does not lex is left as it is."""
    try:
        toks = list(sqltext.tokens(insert, "postgres"))
    except ValueError:
        return insert
    out = []
    for kind, a, b in toks:
        text = insert[a:b]
        if kind == "name":
            text = "`" + text[1:-1].replace('""', '"').upper().replace("`", "``") + "`"
        out.append(text)
    return "".join(out)


def verieql_booleans(insert, cols):
    """One of VeriEQL's `INSERT INTO T VALUES (…)` for PostgreSQL: VeriEQL reads a BOOLEAN as an
    integer and writes 0 and 1, which PostgreSQL does not take for one. `cols` is the pair's schema.
    An INSERT of another shape, or of another number of values than the table has columns, is left
    as it is, for the replay to report."""
    m = re.match(r"\s*INSERT\s+INTO\s+([A-Za-z_][A-Za-z0-9_$]*)\s+VALUES\s*\((.*)\)\s*$", insert, re.I | re.S)
    table = m and {t.lower(): t for t in cols}.get(m.group(1).lower())
    if not table or "BOOLEAN" not in cols[table].values():
        return insert
    body, values, start, depth = m.group(2), [], 0, 0
    try:
        for kind, a, b in sqltext.tokens(body, "postgres"):
            if kind == "punct":
                c = body[a]
                depth += (c == "(") - (c == ")")
                if c == "," and depth == 0:
                    values.append(body[start:a].strip())
                    start = b
    except ValueError:
        return insert
    values.append(body[start:].strip())
    types = list(cols[table].values())
    if len(values) != len(types):
        return insert
    as_bool = {"0": "FALSE", "1": "TRUE"}
    values = [as_bool.get(v, v) if ty == "BOOLEAN" else v for v, ty in zip(values, types)]
    return f"INSERT INTO {m.group(1)} VALUES ({', '.join(values)})"


def value(v, ty, mysql):
    """One value of a cvc5 model as SQL, by its column's type."""
    if v is None:
        return "NULL"
    if ty == "DATE":
        if not re.fullmatch(r"-?\d+", v):
            raise ValueError(v)
        return f"DATE_ADD('{EPOCH}', INTERVAL {int(v)} DAY)" if mysql else f"(DATE '{EPOCH}' + {int(v)})"
    if ty == "TIME":
        n = int(v)
        if not 0 <= n < 86400:
            raise ValueError(f"TIME {v}: no time of day")
        return f"SEC_TO_TIME({n})" if mysql else f"(TIME '00:00:00' + {n} * INTERVAL '1 second')"
    if ty == "VARCHAR":
        return v if v.startswith("'") else "'" + v.replace("'", "''") + "'"
    if ty == "NUMERIC" and "/" in v:
        a, b = v.split("/")
        return f"({a} / {b})" if mysql else f"({a}::numeric / {b})"
    return v


def model_inserts(tables, cols, mysql):
    """A cvc5 model's tables as INSERTs. `cols` is the pair's schema: {table: {column: type}}."""
    spelled = {t.lower(): t for t in cols}
    out = []
    for t in tables:
        name = spelled[t["name"].lower()]
        types = [ty or "INTEGER" for ty in cols[name].values()]
        target = "`" + name.replace("`", "``") + "`" if mysql else '"' + name.lower().replace('"', '""') + '"'
        for vals, mult in t["rows"]:
            row = ", ".join(value(v, ty, mysql) for v, ty in zip(vals, types))
            out += [f"INSERT INTO {target} VALUES ({row})"] * int(mult)
    return out


def main():
    set_, kind, source, out = sys.argv[1:5]
    root = os.environ["CASES_ROOT"]   # set by config.sh
    mysql = suite_engine.engine_of(set_) == "mysql"
    conv = load("make_cases")
    new = set_ not in conv.DIGESTS   # one of SQLution's sets, from make_cases_sqlution.py
    conv.choose("calcite" if new else set_)
    manifest = [json.loads(l) for l in open(f"{root}/{set_}/manifest.jsonl")]

    def key(name):
        name = name if name.endswith(".sql") else name + ".sql"
        return name if set_ == "leetcode" else "all/" + os.path.basename(name)

    def schema(case):
        """The pair's tables: {table: {column: type}}, as its case file has them."""
        if new:
            return load("make_cases_sqlution").read_case(f"{root}/{set_}/cases/{case}")[0].cols
        return conv.Schema(by_case[case].get("schema") or {}).cols

    todo, skipped = {}, 0
    if kind in ("verieql", "c", "b") and not new:
        pairs = [json.loads(l) for l in open(f"{root}/{set_}/{set_}.out")]
        by_case = {m["case"]: p for m, p in zip(manifest, pairs)}
    if kind == "verieql":
        for i, l in enumerate(open(source)):
            d = json.loads(l)
            st = d.get("states") or []
            if not st or st[-1] != "NEQ" or not d.get("counterexample"):
                continue
            case = manifest[d.get("position", i)]["case"]
            ins = [s.strip().rstrip(";") for s in d["counterexample"].split(";\n") if s.strip().upper().startswith("INSERT")]
            if not mysql:
                try:
                    cols = schema(case)
                    ins = [verieql_booleans(s, cols) for s in ins]
                except (KeyError, OSError):
                    pass   # no schema to read the columns' types from: the rows go as written
            todo[case] = ins
    elif kind == "tool":
        for l in open(source):
            d = json.loads(l)
            if d.get("verdict") == "NEQ" and d.get("cex") is not None:   # [] is the empty database
                ins = [s.strip().rstrip(";") for s in d["cex"]]
                todo[key(d["case"])] = [mysql_names(s) for s in ins] if mysql else ins
    elif kind in ("c", "b"):
        for l in open(source):
            d = json.loads(l)
            raw = d.get(f"{kind}_raw") or {}
            if d.get(f"{kind}_bucket") != "model" or not isinstance(raw, dict) or not raw.get("model"):
                continue
            if raw["model"].get("parameters"):
                skipped += 1   # rows alone are not the counterexample: it binds parameters too
                continue
            case = key(d["name"])
            try:
                todo[case] = model_inserts(raw["model"]["tables"], schema(case), mysql)
            except (KeyError, ValueError, OSError):
                skipped += 1   # a value no column of the schema holds: nothing to replay
    else:
        sys.exit(f"unknown kind {kind!r}: verieql, c, b or tool")

    if os.environ.get("REPLAY_CASES"):   # a sample: only its cases
        keep = {l.strip() for l in open(os.environ["REPLAY_CASES"]) if l.strip()}
        todo = {c: w for c, w in todo.items() if c in keep}
    with open(out, "w") as f:
        for case in sorted(todo):
            f.write(json.dumps({"case": case, "witness": todo[case]}) + "\n")
    print(f"{set_} {kind}: {len(todo)} counterexamples into {out}" + (f", {skipped} models not written" if skipped else ""))


if __name__ == "__main__":
    main()
