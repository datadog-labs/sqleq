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
  not-replayable  a value Postgres has not got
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
    """A FOREIGN KEY whose parent table neither query reads constrains nothing the queries see: any
    child row can be given a parent. The replay leaves its REFERENCES out (the child's NOT NULL stays)."""
    text = " ".join(queries).upper()
    for ct in schema.fks:   # each reference has its parent table second, in either converter's Schema
        schema.fks[ct] = [fk for fk in schema.fks[ct]
                          if re.search(r"\b" + re.escape(fk[1].upper()) + r"\b", text)]


# psql prints a NULL as nothing, as it prints '', and joins fields with |, which a text may hold: a row
# (NULL, '') would read as ('', NULL). A NULL is printed as a mark and fields are joined by the unit
# separator, neither of which a counterexample's text holds.
NULL_MARK, FIELD_SEP = "\x01NULL\x01", "\x1f"


def psql(script):
    r = subprocess.run([f"{PG}/psql", "-h", sock, "-U", "postgres", "-X", "-q", "-At", "-F", FIELD_SEP,
                        "-P", f"null={NULL_MARK}", "-v", "ON_ERROR_STOP=1", "-d", "postgres"],
                       input=script, text=True, capture_output=True, timeout=60)
    return r.returncode, r.stdout, r.stderr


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
        a, b = (conv.statement(q) for q in pair)
        try:
            rc, _, err = psql("BEGIN;\n" + ddl + "\n" + "\n".join(inserts) + "\nROLLBACK;\n")
            if rc != 0:
                out.write(json.dumps({"case": case, "outcome": "breaks-schema", "detail": first(err)}) + "\n")
                continue
            rc, so, err = psql("BEGIN;\n" + ddl + "\n" + "\n".join(inserts) + "\n\\echo ===A\n" + a
                               + "\n\\echo ===B\n" + b + "\nROLLBACK;\n")
        except subprocess.TimeoutExpired:
            out.write(json.dumps({"case": case, "outcome": "query-fails", "detail": "timeout"}) + "\n")
            continue
        if rc != 0:
            out.write(json.dumps({"case": case, "outcome": "query-fails", "detail": first(err)}) + "\n")
            continue
        ra = so.split("===A\n", 1)[1].split("===B\n", 1)[0].splitlines()
        rb = so.split("===B\n", 1)[1].splitlines()
        o = "differ" if sorted(ra) != sorted(rb) else "equal"
        out.write(json.dumps({"case": case, "outcome": o, "detail": f"{len(ra)} vs {len(rb)} rows"}) + "\n")
print(f"{SET} {KIND}: {len(todo)} replayed into {OUT}")
