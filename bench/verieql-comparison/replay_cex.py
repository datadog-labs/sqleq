#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Replay counterexamples on PostgreSQL 17, under the schema the converter wrote (CHECKs and FKs included).

    python3 -I replay_cex.py SET KIND SOURCE OUT.jsonl
      SET    calcite | literature | leetcode | spider | sparksql | sparksql_eq
      KIND   verieql  SOURCE is a VeriEQL .out (its NEQ lines carry the counterexample as SQL)
             c | b    SOURCE is a sqleq-check --jsonl run; c replays the cvc5 axis's exact models,
                      b cvc5-bounded's
             tool     SOURCE is a run_TOOL.sh run: each NEQ line's "cex" is a list of INSERTs

Each output line: {"case", "outcome", "detail"}, outcome one of
  differ          the two queries' results differ as bags: a real counterexample
  equal           they agree on this database
  breaks-schema   Postgres refuses a row: it breaks a constraint (or a type) of the schema
  query-fails     a query fails on Postgres (MySQL only syntax, say)
  incomparable    both run, and Postgres cannot compare their results: an integer column against a
                  text one, say. Two results of different numbers of columns differ.
  not-replayable  a value Postgres has not got
Postgres compares the two results itself, as bags, by each column type's equality (EXCEPT ALL both
ways): 2.0 and 2.00 are one value, and a NULL matches a NULL.
The pair's schema, constraints and queries come from target/verieql/SET/SET.out, line for line with
manifest.jsonl, so every source is keyed by the same case path. For SQLution's sets they come from
the case file itself: their SET.out tells VeriEQL and Polygon more than the case file states.
"""
import atexit, importlib.util, json, os, re, shutil, subprocess, sys, tempfile

SET, KIND, SOURCE, OUT = sys.argv[1:5]
ROOT = os.environ["CASES_ROOT"]   # set by config.sh
PG = os.environ["PG_BIN"]
EPOCH = "1970-01-01"   # day 0 of an exact date literal in sqleq-cvc5
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("conv", os.path.join(HERE, "make_cases.py"))
conv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(conv)
NEW = SET not in conv.DIGESTS   # one of SQLution's sets, from make_cases_sqlution.py
conv.choose("calcite" if NEW else SET)   # the set's own schema rules, as make_cases.py wrote the cases
if NEW:
    spec = importlib.util.spec_from_file_location("sqlution_cases", os.path.join(HERE, "make_cases_sqlution.py"))
    new = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(new)

manifest = [json.loads(l) for l in open(f"{ROOT}/{SET}/manifest.jsonl")]
pairs = [json.loads(l) for l in open(f"{ROOT}/{SET}/{SET}.out")]
assert len(manifest) == len(pairs)
by_case = {m["case"]: p for m, p in zip(manifest, pairs)}


def key(name):
    return name if SET == "leetcode" else "all/" + os.path.basename(name)


# what to replay: case -> list of (table, [sql value text]) rows, or a ready list of INSERTs
todo = {}
if KIND == "verieql":
    for i, l in enumerate(open(SOURCE)):
        d = json.loads(l)
        st = d.get("states") or []
        if not st or st[-1] != "NEQ" or not d.get("counterexample"):
            continue
        pos = d.get("position", i)
        case = manifest[pos]["case"]
        ins = [s.strip() for s in d["counterexample"].split(";\n") if s.strip().upper().startswith("INSERT")]
        todo[case] = ("sql", ins)
elif KIND == "tool":
    for l in open(SOURCE):
        d = json.loads(l)
        if d.get("verdict") == "NEQ" and d.get("cex") is not None:   # [] is the empty database
            todo[d["case"]] = ("sql", d["cex"])
else:
    for l in open(SOURCE):
        d = json.loads(l)
        raw = d.get(f"{KIND}_raw") or {}
        if d.get(f"{KIND}_bucket") == "model" and isinstance(raw, dict) and raw.get("model"):
            todo[key(d["name"])] = ("model", raw["model"]["tables"])

if os.environ.get("REPLAY_CASES"):  # a sample: replay only its cases
    keep = {l.strip() for l in open(os.environ["REPLAY_CASES"]) if l.strip()}
    todo = {c: v for c, v in todo.items() if c in keep}

tmp = tempfile.mkdtemp(prefix="replay-")
data, sock = os.path.join(tmp, "data"), os.path.join(tmp, "s")
os.mkdir(sock)
subprocess.run([f"{PG}/initdb", "-D", data, "-U", "postgres", "--no-sync", "-E", "UTF8", "--locale=C"],
               check=True, capture_output=True)
subprocess.run([f"{PG}/pg_ctl", "-D", data, "-w", "-l", os.path.join(tmp, "log"), "-o",
                f"-k {sock} -c listen_addresses='' -c fsync=off", "start"], check=True, capture_output=True)
atexit.register(lambda: (subprocess.run([f"{PG}/pg_ctl", "-D", data, "-m", "immediate", "stop"],
                                        capture_output=True), shutil.rmtree(tmp, ignore_errors=True)))
# VeriEQL reads BOOLEAN as an integer and writes its counterexamples' booleans as 0 and 1: let an INSERT
# assign an integer to a boolean column (this throwaway cluster only; expressions are unaffected)
subprocess.run([f"{PG}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-d", "postgres", "-c",
                "UPDATE pg_cast SET castcontext = 'a' WHERE castsource = 'int4'::regtype AND casttarget = 'bool'::regtype"],
               check=True, capture_output=True)


def drop_unread_parents(schema, queries):
    """A FOREIGN KEY whose parent table neither query reads constrains nothing the queries see, when
    any child row can be given a parent: the replay leaves its REFERENCES out (the child's NOT NULL
    stays). That holds only while the parent has no CHECK and no reference of its own, which the row
    it needs could break, so then the REFERENCES stays. Leaving one out can free its table in turn."""
    text = " ".join(queries).upper()
    checks = getattr(schema, "checks", {})   # SQLution's sets carry no CHECK

    def free(parent):
        return not (re.search(r"\b" + re.escape(parent.upper()) + r"\b", text)
                    or checks.get(parent) or schema.fks.get(parent))

    while True:   # each reference has its parent table second, in either converter's Schema
        kept = {ct: [fk for fk in fks if not free(fk[1])] for ct, fks in schema.fks.items()}
        if all(len(kept[ct]) == len(schema.fks[ct]) for ct in kept):
            return
        schema.fks.update(kept)


def psql(script):
    r = subprocess.run([f"{PG}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-At",
                        "-v", "ON_ERROR_STOP=1", "-d", "postgres"],
                       input=script, text=True, capture_output=True, timeout=60)
    return r.returncode, r.stdout, r.stderr


def compare(a, b):
    """Postgres's own comparison of the two results, each query run once: the rows of each, and the
    rows of each that the other has not, as bags, by the column types' equality (so 2.0 is 2.00, a
    NULL is a NULL, and the integer 1 is not the text '1': the comparison fails instead)."""
    # names no table has: the second query would read a table "a" as the first one's result
    return (f'WITH "result 1" AS MATERIALIZED (\n{a}\n), "result 2" AS MATERIALIZED (\n{b}\n)\n'
            'SELECT (SELECT count(*) FROM "result 1"), (SELECT count(*) FROM "result 2"),\n'
            '       (SELECT count(*) FROM (TABLE "result 1" EXCEPT ALL TABLE "result 2") "only 1"),\n'
            '       (SELECT count(*) FROM (TABLE "result 2" EXCEPT ALL TABLE "result 1") "only 2");')


def value(v, ty):
    if v is None:
        return "NULL"
    if ty == "DATE":
        if not re.fullmatch(r"-?\d+", v):
            raise ValueError(v)
        return f"(DATE '{EPOCH}' + {int(v)})"
    if ty == "TIME":
        n = int(v)
        if not 0 <= n < 86400:
            raise ValueError(f"TIME {v}: no time of day")
        return f"(TIME '00:00:00' + {n} * INTERVAL '1 second')"
    if ty == "VARCHAR":
        return v if v.startswith("'") else "'" + v.replace("'", "''") + "'"
    if ty == "NUMERIC" and "/" in v:
        a, b = v.split("/")
        return f"({a}::numeric / {b})"
    return v


def first(err):
    lines = err.strip().splitlines()
    return lines[0] if lines else ""


with open(OUT, "w") as out:
    for case, (kind, payload) in sorted(todo.items()):
        d = by_case.get(case)
        if d is None:
            out.write(json.dumps({"case": case, "outcome": "not-replayable", "detail": "no such case"}) + "\n")
            continue
        try:
            if NEW:
                schema, pair = new.read_case(f"{ROOT}/{SET}/cases/{case}")
                drop_unread_parents(schema, pair)
            else:
                schema, pair = conv.Schema(d.get("schema") or {}), d["pair"]
                for c in sorted(d.get("constraint") or [], key=lambda c: not (isinstance(c, dict) and "primary" in c)):
                    schema.add(c)
                drop_unread_parents(schema, pair)
            ddl = schema.ddl()
            # a FOREIGN KEY is checked once every row is in (SET CONSTRAINTS ALL IMMEDIATE below): rows
            # may come in any order, and a table may refer to itself in a cycle
            ddl = re.sub(r'(REFERENCES (?:"(?:[^"]|"")*"|\S+) \([^)]*\))', r"\1 DEFERRABLE INITIALLY DEFERRED", ddl)
        except Exception as e:  # a constraint the converter dropped is dropped here too
            out.write(json.dumps({"case": case, "outcome": "not-replayable", "detail": f"schema: {e}"}) + "\n")
            continue
        types = {t.lower(): [ty or "INTEGER" for ty in cols.values()] for t, cols in schema.cols.items()}
        try:
            if kind == "sql":
                inserts = [s.rstrip(";") + ";" for s in payload]
            else:
                inserts = []
                for t in payload:
                    tys = types[t["name"]]
                    for vals, mult in t["rows"]:
                        row = ", ".join(value(v, ty) for v, ty in zip(vals, tys))
                        inserts += [f'INSERT INTO "{t["name"]}" VALUES ({row});'] * int(mult)
        except (ValueError, KeyError) as e:
            out.write(json.dumps({"case": case, "outcome": "not-replayable", "detail": str(e)}) + "\n")
            continue
        inserts.append("SET CONSTRAINTS ALL IMMEDIATE;")
        a, b = (conv.statement(q)[:-1] for q in pair)   # no final semicolon: each goes in a WITH
        db = "BEGIN;\n" + ddl + "\n" + "\n".join(inserts) + "\n"
        try:
            rc, _, err = psql(db + "ROLLBACK;\n")
            if rc != 0:
                out.write(json.dumps({"case": case, "outcome": "breaks-schema", "detail": first(err)}) + "\n")
                continue
            # each query alone, its rows thrown away: one that fails fails here, not in the comparison;
            # then each one's columns (\gdesc: a line a column), and the comparison
            rc, so, err = psql(db + "\\o /dev/null\n" + a + ";\n" + b + ";\n\\o\n\\echo ===1\n" + a
                               + "\n\\gdesc\n\\echo ===2\n" + b + "\n\\gdesc\n\\echo ===3\n" + compare(a, b)
                               + "\nROLLBACK;\n")
        except subprocess.TimeoutExpired:
            out.write(json.dumps({"case": case, "outcome": "query-fails", "detail": "timeout"}) + "\n")
            continue
        if "===3\n" not in so:
            out.write(json.dumps({"case": case, "outcome": "query-fails", "detail": first(err)}) + "\n")
            continue
        ca = so.split("===1\n", 1)[1].split("===2\n", 1)[0].splitlines()
        cb = so.split("===2\n", 1)[1].split("===3\n", 1)[0].splitlines()
        if len(ca) != len(cb):   # never one bag, whatever the rows
            out.write(json.dumps({"case": case, "outcome": "differ",
                                  "detail": f"results of {len(ca)} and {len(cb)} columns"}) + "\n")
            continue
        if rc != 0:   # both ran, and Postgres cannot compare their columns' types
            out.write(json.dumps({"case": case, "outcome": "incomparable", "detail": first(err)}) + "\n")
            continue
        na, nb, only_a, only_b = map(int, so.split("===3\n", 1)[1].split("|"))
        o = "differ" if only_a or only_b else "equal"
        out.write(json.dumps({"case": case, "outcome": o, "detail": f"{na} vs {nb} rows"
                              + (f", {only_a} and {only_b} unmatched" if o == "differ" else "")}) + "\n")
print(f"{SET} {KIND}: {len(todo)} replayed into {OUT}")
