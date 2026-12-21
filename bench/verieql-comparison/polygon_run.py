#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Run Polygon (Zhao, Wang and Wang, PLDI 2025) on one set, a pair at a time per worker.

    $POLYGON_PY -I polygon_run.py SET OUT.jsonl   # every pair, T s each, J at once (resumes)
    $POLYGON_PY -P -s polygon_run.py --pair DIR    # one pair, DIR/pair.json -> DIR/result.json: what a worker runs

Polygon only refutes: it looks for a database of at most `bound` rows a table on which the two
queries differ, keeping at most k rows of each operator's output and widening that on conflict.
Each pair runs `Environment(schema, constraints, bound, default_k, time_budget=T).check(q1, q2)` in
a fresh process of its own session, killed with its z3s at T + 3 s. bound and k are Polygon's own
runners': literature 3 and 4 (evaluation/literature/run.py), calcite 2 and 16 (calcite/online.py),
LeetCode 2 (3 to 5 for six problems) and 4, order by 2 (leetcode/online.py). On SQLution's sets, 2
and 16, as SQLution's own Polygon runner for Spark SQL (benchmarks/sparksql/run_polygon.py). Polygon's MySQL check
of a counterexample is skipped: bench/compare replays it on the set's engine. A worker runs with
PYTHONHASHSEED=0 (Polygon encodes a string as its Python hash), so -P -s instead of -I, which
would ignore that variable; both keep the script's and the current directory out of sys.path.

Input: line i of $CASES_ROOT/SET/SET.out (manifest line i), VeriEQL's `schema`, `constraint` and
`pair`, the queries unchanged (Polygon's runners pass the same jsonlines) but for the one query
make_cases.py corrects, as the case file has it. A made-up line:

    schema {"SALES": {"ID": "INT", "SHOPID": "INT", "N": "INT"}}, constraint
    [{"primary": [{"value": "SALES__ID"}]}, {"foreign": [{"value": "SALES__SHOPID"}, {"value": "SHOPS__ID"}]},
     {"gt": [{"value": "SALES__N"}, 0]}]
    -> [{"TableName": "sales", "PKeys": [], "FKeys": [],
         "Others": [{"Name": "id", "Type": "int"}, {"Name": "shopid", "Type": "int"}, {"Name": "n", "Type": "int"}]}]
       + [{"primary": ["sales.id"]}, {"eq": ["sales.shopid", "shops.id"]}, {"not_null": "sales.shopid"},
          {"gt": ["sales.n", 0]}, {"not_null": "sales.n"}]

Every column goes in Others, in VeriEQL's order (Polygon puts PKeys first, which `SELECT *` would
see); keys and references are the `primary` and `eq` constraints Polygon makes of PKeys and FKeys.

| VeriEQL                        | Polygon                                                      |
|--------------------------------|--------------------------------------------------------------|
| INT, None; BOOL, BOOLEAN       | int; boolean (an integer to Polygon, as in its Calcite schema) |
| VARCHAR, DATE, TIME, NUMERIC   | varchar, date, time, numeric (an integer to Polygon)         |
| ENUM,A,B                       | enum,A,B: Polygon holds the column to A and B, VeriEQL does not |
| primary [a, b]                 | primary [a, b]: distinct and NOT NULL                        |
| foreign [c, p]                 | eq [c, p], and c NOT NULL (VeriEQL's reference is false on NULL) |
| not_null a                     | not_null a                                                   |
| gt/gte/lt/lte/neq [a, 0 or b]  | the same, within a row, a (and b) NOT NULL; b of another table: dropped |
| in [a, [v...]]                 | enum [a, [v...]], a NOT NULL                                 |
| between [a, lo, hi]            | gte [a, lo], lte [a, hi], a NOT NULL                         |
| imply, inc, consec             | dropped: Polygon's encoder has none of them                  |

Out: one line per pair, {"case", "verdict", "k", "seconds", "cex", "note"}:
NEQ (cex: one INSERT per row, the case file's names and types; [] is the empty database), BOUNDED
(Polygon's EQU: no counterexample found with up to k = bound rows a table, never a proof; an operator
keeps at most k rows, so a join of two 3-row tables is cut to 4), TIMEOUT (Polygon's TMO, or killed),
UNSUPPORTED (its parser fails, or it raises NotImplementedError), ERROR (any other exception; `note`
has its first line). `note` also names the constraints dropped.
"""
import concurrent.futures, datetime, importlib.util, json, os, shutil, signal, subprocess, sys, tempfile, \
    time, traceback

HERE = os.path.dirname(os.path.abspath(__file__))
GRACE = 3   # seconds past T before a pair's processes are killed
OPS = ["filter", "project", "union", "inner join", "left join", "right join", "full join", "product", "order by"]
TYPE = {"INT": "int", "NONE": "int", "BOOL": "boolean", "BOOLEAN": "boolean", "VARCHAR": "varchar",
        "DATE": "date", "TIME": "time", "NUMERIC": "numeric"}
UNSUPPORTED = {"NotImplementedError", "NotSupportedError", "ParserSyntaxError", "ParseException"}


def settings(set_, problem):
    """(bound, default_k) as Polygon's runner for the set has them."""
    if set_ == "literature":
        return 3, dict.fromkeys(OPS, 4)
    if set_ in ("calcite", "spider", "sparksql", "sparksql_eq"):
        return 2, dict.fromkeys(OPS, 16)
    bound = {619: 3, 1050: 3, 1398: 3, 1661: 4, 596: 5, 1149: 5}.get(int(problem) if problem.isdigit() else 0, 2)
    return bound, {**dict.fromkeys(OPS, 4), "order by": 2}


class Drop(Exception):
    """A constraint Polygon cannot be given."""


def attr(ref, schema):
    """{"value": "T__C"} as Polygon's "t.c"."""
    if not (isinstance(ref, dict) and set(ref) == {"value"} and isinstance(ref["value"], str)):
        raise Drop("not a column")
    t, sep, c = ref["value"].partition("__")
    if not sep or c not in schema.get(t, {}):
        raise Drop("an unknown column")
    return f"{t.lower()}.{c.lower()}"


def const(v):
    if isinstance(v, int) and not isinstance(v, bool):
        return v
    if isinstance(v, dict) and set(v) == {"date"}:
        return datetime.date.fromisoformat(v["date"])
    raise Drop("a constant Polygon compares as no integer")


def constraint(c, schema):
    """VeriEQL's constraint as a list of Polygon's."""
    (kind, ops), = c.items()
    nn = lambda *a: [{"not_null": x} for x in a]
    if kind == "primary":
        cols = [attr(o, schema) for o in ops]
        if len({x.split(".")[0] for x in cols}) != 1:
            raise Drop("columns of two tables")
        return [{"primary": cols}]
    if kind == "foreign":
        a = attr(ops[0], schema)
        return [{"eq": [a, attr(ops[1], schema)]}] + nn(a)
    if kind == "not_null":
        return nn(attr(ops, schema))
    if kind in ("gt", "gte", "lt", "lte", "neq"):
        a = attr(ops[0], schema)
        if isinstance(ops[1], dict) and "value" in ops[1]:
            b = attr(ops[1], schema)
            if a.split(".")[0] != b.split(".")[0]:
                raise Drop("columns of two tables")
            return [{kind: [a, b]}] + nn(a, b)
        return [{kind: [a, const(ops[1])]}] + nn(a)
    if kind == "in":
        a = attr(ops[0], schema)
        vals = [v["literal"] if isinstance(v, dict) and set(v) == {"literal"} else const(v) for v in ops[1]]
        return [{"enum": [a, vals]}] + nn(a)
    if kind == "between":
        a = attr(ops[0], schema)
        return [{"gte": [a, const(ops[1])]}, {"lte": [a, const(ops[2])]}] + nn(a)
    raise Drop("Polygon has none")


def polygon_input(d):
    """(schema, constraints, dropped) for Polygon's Environment, from one line of SET.out."""
    schema = d.get("schema") or {}
    tables = []
    for t, cols in schema.items():
        others = []
        for c, ty in cols.items():
            ty = str(ty)
            p = "enum" + ty[4:] if ty.upper().startswith("ENUM") else TYPE.get(ty.upper(), "int")
            others.append({"Name": c.lower(), "Type": p})
        tables.append({"TableName": t.lower(), "PKeys": [], "FKeys": [], "Others": others})
    cons, dropped = [], []
    for c in d.get("constraint") or []:
        try:
            cons += constraint(c, schema)
        except (Drop, AttributeError, IndexError, KeyError, TypeError, ValueError):
            dropped.append(next(iter(c), "?") if isinstance(c, dict) else "?")
    return tables, cons, dropped


# ---- one pair, in its own process

def describe(e):
    """An exception as (one line naming where in Polygon it was raised, whether Polygon refuses the pair)."""
    name = type(e).__name__
    tb = traceback.extract_tb(e.__traceback__)
    where = f" ({os.path.basename(tb[-1].filename)}:{tb[-1].lineno})" if tb else ""
    msg = "" if name == "ParserSyntaxError" else (str(e).strip().splitlines() or [""])[0][:160]
    refused = name in UNSUPPORTED or any(f.filename.endswith("sql_parser.py") for f in tb)
    return f"{name}{where}" + (f": {msg}" if msg else ""), refused


def one(work):
    """Run DIR/pair.json, write DIR/result.json: {"status", "cex", "error", "refused"}."""
    import logging
    import multiprocess
    sys.path.insert(0, os.environ["POLYGON_DIR"])
    multiprocess.set_start_method("fork", force=True)   # as on Linux, where Polygon was evaluated
    from sql_testing.environment import Environment
    from sql_testing.logger import logger

    errors = os.path.join(work, "errors.jsonl")

    class Keep(logging.Handler):
        """Polygon logs an exception and answers ERR: keep it, from its search process too."""
        def emit(self, record):
            e = sys.exc_info()[1]
            line, refused = describe(e) if e is not None else (record.getMessage().strip()[:160], False)
            with open(errors, "a") as f:
                f.write(json.dumps({"error": line, "refused": refused}) + "\n")

    logger.setLevel(logging.ERROR)   # as evaluation/leetcode/online.py
    logger.propagate = False
    logger.addHandler(Keep())
    # a date constant was written as {"$date": iso}; Polygon's encoder takes a datetime.date
    undate = lambda o: datetime.date.fromisoformat(o["$date"]) if set(o) == {"$date"} else o
    p = json.load(open(os.path.join(work, "pair.json")), object_hook=undate)
    out = {"status": None, "cex": None, "error": None, "refused": False}
    try:
        env = Environment(p["schema"], p["constraints"], bound=p["bound"], default_k=p["k"], time_budget=p["T"])
        eq, cex, _, _, ret = env.check(*p["pair"], use_precise_encoding=False)
        out["status"], out["cex"] = ret.get("status"), cex
    except Exception as e:   # the parser runs here, before the search process
        out["status"] = "ERR"
        out["error"], out["refused"] = describe(e)
    if out["status"] in ("ERR", None) and out["error"] is None and os.path.exists(errors):
        out.update(json.loads(open(errors).readline()))   # the first one Polygon logged
    with open(os.path.join(work, "result.json"), "w") as f:
        json.dump(out, f, default=str)
    os._exit(0)


# ---- the set

def load_conv(set_):
    spec = importlib.util.spec_from_file_location("conv", os.path.join(HERE, "make_cases.py"))
    conv = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(conv)
    conv.choose(set_ if set_ in conv.DIGESTS else "calcite")   # the set's types; SQLution's sets have Calcite's
    return conv


def literal(v, ty):
    """A value of Polygon's counterexample as a PostgreSQL literal of the case file's column type."""
    if v is None:
        return "NULL"
    if ty == "BOOLEAN":
        return "true" if v not in (0, False, "0") else "false"
    if isinstance(v, bool):
        return str(int(v))
    if isinstance(v, (int, float)) and ty in ("INTEGER", "NUMERIC"):
        return str(v)
    return "'" + str(v).replace("'", "''") + "'"


def inserts(cex, schema, conv):
    """{table: [[columns], [row], ...]} as INSERTs, with the case file's names and types."""
    out = []
    for t, cols in schema.items():
        rows = cex.get(t.lower()) or cex.get(t) or []
        if len(rows) < 2:
            continue
        lower = {c.lower(): (c, conv.TYPES.get(str(ty).upper(), "VARCHAR" if str(ty).upper().startswith("ENUM")
                                                   else None) or "INTEGER") for c, ty in cols.items()}
        head = [lower[h.lower()] for h in rows[0]]
        names = ", ".join(conv.ident(c) for c, _ in head)
        for r in rows[1:]:
            vals = ", ".join(literal(v, ty) for v, (_, ty) in zip(r, head))
            out.append(f"INSERT INTO {conv.ident(t)} ({names}) VALUES ({vals});")
    return out


def run_pair(set_, d, m, T, conv):
    schema, cons, dropped = polygon_input(d)
    bound, k = settings(set_, str(m.get("problem", "")))
    budget = int(T) if float(T).is_integer() else float(T)
    work = tempfile.mkdtemp(prefix="polygon-")
    row = {"case": m["case"], "verdict": "ERROR", "k": None, "seconds": None, "cex": None, "note": ""}
    try:
        with open(os.path.join(work, "pair.json"), "w") as f:
            json.dump({"schema": schema, "constraints": cons, "bound": bound, "k": k, "T": budget,
                       "pair": d["pair"]}, f, default=lambda o: {"$date": o.isoformat()})
        env = {k_: v for k_, v in os.environ.items() if not k_.startswith("PYTHON")}
        env["PYTHONHASHSEED"] = "0"
        cmd = [sys.executable, "-P", "-s"]
        if sys.pycache_prefix:
            cmd += ["-X", f"pycache_prefix={sys.pycache_prefix}"]
        t0 = time.time()
        with open(os.path.join(work, "log"), "w") as log:
            p = subprocess.Popen(cmd + [os.path.abspath(__file__), "--pair", work], cwd=work, env=env,
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
            try:
                p.wait(timeout=T + GRACE)
            except subprocess.TimeoutExpired:
                pass
            row["seconds"] = round(time.time() - t0, 6)
            try:
                os.killpg(p.pid, signal.SIGKILL)   # the pair's z3s and Polygon's processes, whatever is left
            except (ProcessLookupError, PermissionError):
                pass
            p.wait()
        res = os.path.join(work, "result.json")
        if not os.path.exists(res):
            if row["seconds"] >= T + GRACE:
                row["verdict"], row["note"] = "TIMEOUT", f"killed at {T + GRACE:g} s"
            else:
                tail = open(os.path.join(work, "log")).read().strip().splitlines()
                row["note"] = f"exit {p.returncode}" + (f": {tail[-1][:160]}" if tail else "")
            return row
        r = json.load(open(res))
        s = r["status"]
        if s == "NEQ":
            row["verdict"], row["k"] = "NEQ", bound
            try:
                row["cex"] = inserts(r["cex"], d.get("schema") or {}, conv)
            except Exception as e:
                row["note"] = f"no cex: {describe(e)[0]}"
        elif s == "EQU":
            row["verdict"], row["k"] = "BOUNDED", bound
        elif s == "TMO":
            row["verdict"] = "TIMEOUT"
        elif s == "ERR":
            row["verdict"] = "UNSUPPORTED" if r.get("refused") else "ERROR"
            row["note"] = r.get("error") or "ERR, nothing logged"
        else:
            row["note"] = f"status {s!r}: Polygon's search process died"
        if dropped:
            row["note"] = "; ".join(x for x in (row["note"], "dropped: " + ", ".join(dropped)) if x)
        return row
    finally:
        shutil.rmtree(work, ignore_errors=True)


def main():
    if sys.argv[1] == "--pair":
        one(sys.argv[2])
    set_, out = sys.argv[1], sys.argv[2]
    root, runs = os.environ["CASES_ROOT"], os.environ["RUNS"]
    T, J = float(os.environ["T"]), int(os.environ["J"])
    conv = load_conv(set_)
    manifest = [json.loads(l) for l in open(f"{root}/{set_}/manifest.jsonl") if l.strip()]
    lines = [conv.corrected(json.loads(l))[0] for l in open(f"{root}/{set_}/{set_}.out") if l.strip()]
    assert len(manifest) == len(lines)
    chosen = range(len(manifest))
    sample = f"{runs}/{set_}/sample.positions"   # a LeetCode sample: only these lines
    if os.path.exists(sample):
        chosen = [int(l) for l in open(sample) if l.strip()]
    done = set()
    if os.path.exists(out):
        for l in open(out):
            try:
                done.add(json.loads(l)["case"])
            except ValueError:
                pass   # a line cut off by an interrupted run
    todo = [i for i in chosen if manifest[i]["case"] not in done]
    print(f"polygon {set_}: {len(chosen)} pairs, {len(chosen) - len(todo)} done, {len(todo)} to run, "
          f"T {T:g} s, J {J}", file=sys.stderr, flush=True)
    t0 = time.time()
    with open(out, "a") as w, concurrent.futures.ThreadPoolExecutor(J) as ex:
        if w.tell() and open(out, "rb").read()[-1:] != b"\n":
            w.write("\n")   # after a line cut off by an interrupted run
        futures = [ex.submit(run_pair, set_, lines[i], manifest[i], T, conv) for i in todo]
        for f in concurrent.futures.as_completed(futures):
            w.write(json.dumps(f.result()) + "\n")
            w.flush()
    print(f"polygon {set_}: {len(todo)} run in {time.time() - t0:.0f} s", file=sys.stderr)


if __name__ == "__main__":
    main()
