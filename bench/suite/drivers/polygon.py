#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""Polygon (Zhao, Wang and Wang, PLDI 2025) on the lines the suite's export/to_polygon.py writes.

    $POLYGON_PY -I drivers/polygon.py IN.jsonl OUT.jsonl

An item's `line` holds the arguments of Polygon's own call, `schema`, `constraints` and `pair`:
each pair is `Environment(schema, constraints, bound, default_k, time_budget=T).check(q1, q2)`
in a fresh process in a session of its own (../../verieql-comparison/polygon_run.py --pair,
with PYTHONHASHSEED=0: Polygon encodes a string as its Python hash), killed with its z3s at
`T + grace`. Polygon's own MySQL check of a counterexample is skipped, as there.

Polygon only refutes: it looks for a database of at most `bound` rows a table on which the two
queries differ, keeping at most k rows of each operator's output. The bound and k are the
caller's, and Polygon's authors chose them set by set:

    verieql-literature   bound 3, k 4                         (evaluation/literature/run.py)
    verieql-calcite      bound 2, k 16                        (evaluation/calcite/online.py)
    verieql-leetcode     bound 2 (3 to 5 for six problems), k 4, order by 2   (evaluation/leetcode/online.py)
    any other set        $POLYGON_BOUND, $POLYGON_K and, for order by, $POLYGON_K_ORDER_BY: the run's settings

Every row says which it ran with: `bound`, `default_k`, `order_by_k`, and `settings`.

    Polygon's status      the row
    NEQ                   NEQ, k the bound, cex the rows
    EQU                   BOUNDED, k the bound: no counterexample with up to k rows a table, never a proof
    TMO, or killed        TIMEOUT
    ERR                   UNSUPPORTED when its parser fails or it raises NotImplementedError; else ERROR
    none                  ERROR: the process ended without a result

`raw` is Polygon's status. `cex` is one INSERT a row, tables and columns named as the case file
names them; where a name is not the case file's, `cex` is null, `model` has Polygon's rows as it
gave them, and `note` says why.
"""
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import case_names   # noqa: E402
import rows         # noqa: E402

CHILD = os.path.join(os.environ.get("BENCH") or os.path.join(HERE, "..", "..", "verieql-comparison"), "polygon_run.py")
OPS = ["filter", "project", "union", "inner join", "left join", "right join", "full join", "product", "order by"]
AUTHORS = {"verieql-literature": (3, 4, 4), "verieql-calcite": (2, 16, 16)}   # set: bound, k, k of order by
LEETCODE = {"619": 3, "1050": 3, "1398": 3, "1661": 4, "596": 5, "1149": 5}   # problem: bound (2 otherwise)


def settings(case):
    """(bound, k, k of order by, whose they are) for a pair of $SUITE_SET."""
    name = os.environ.get("SUITE_SET", "")
    if name in AUTHORS:
        return AUTHORS[name] + ("Polygon's runner for the set",)
    if name == "verieql-leetcode":
        return LEETCODE.get(case.split("/")[0], 2), 4, 2, "Polygon's runner for the set"
    try:
        return (int(os.environ["POLYGON_BOUND"]), int(os.environ["POLYGON_K"]), int(os.environ["POLYGON_K_ORDER_BY"]),
                "the run's: Polygon's authors set none for the set")
    except (KeyError, ValueError):
        raise RuntimeError("POLYGON_BOUND, POLYGON_K and POLYGON_K_ORDER_BY must be numbers: the set is none of Polygon's")


def literal(v, ty):
    """A value of Polygon's counterexample as SQL, by the type the exporter told Polygon."""
    if v is None:
        return "NULL"
    if ty == "boolean":
        return "FALSE" if v in (0, False, "0") else "TRUE"
    if isinstance(v, bool):
        return str(int(v))
    if isinstance(v, (int, float)) and ty in ("int", "numeric"):
        return str(v)
    return "'" + str(v).replace("'", "''") + "'"


def inserts(cex, schema, names):
    """{table: [[columns], [row], ...]} as INSERTs in the case file's names, tables in the schema's order."""
    out = []
    for table in schema:
        name = table["TableName"]
        data = cex.get(name) or cex.get(name.lower()) or []
        if len(data) < 2:
            continue
        types = {c["Name"].lower(): c["Type"] for kind in ("PKeys", "Others") for c in table.get(kind) or []}
        head = data[0]
        for row in data[1:]:
            out.append(names.insert(name, head, [literal(v, types.get(str(h).lower(), "varchar")) for h, v in zip(head, row)]))
    return out


def answer(item):
    line = item["line"]
    bound, k, order_by, whose = settings(item["case"])
    budget = int(rows.T) if float(rows.T).is_integer() else rows.T
    more = {"raw": None, "bound": bound, "default_k": k, "order_by_k": order_by, "settings": whose}
    work = tempfile.mkdtemp(prefix="polygon-")
    try:
        with open(os.path.join(work, "pair.json"), "w") as f:   # a date constant stays {"$date": iso}: the child reads it back
            json.dump({"schema": line["schema"], "constraints": line["constraints"], "bound": bound,
                       "k": dict(dict.fromkeys(OPS, k), **{"order by": order_by}), "T": budget, "pair": line["pair"]}, f)
        env = {name: v for name, v in os.environ.items() if not name.startswith("PYTHON")}
        env["PYTHONHASHSEED"] = "0"
        env["TMPDIR"] = work   # what the pair's processes write goes with the pair
        env["PATH"] = os.path.dirname(sys.executable) + os.pathsep + env.get("PATH", "")   # Polygon runs `z3` from PATH: z3-solver's
        cmd = [sys.executable, "-P", "-s"]
        if os.environ.get("TOOLS"):
            cmd += ["-X", "pycache_prefix=" + os.path.join(os.environ["TOOLS"], "polygon-pycache")]
        t0 = time.time()
        with open(os.path.join(work, "log"), "w") as log:
            p = subprocess.Popen(cmd + [CHILD, "--pair", work], cwd=work, env=env, stdin=subprocess.DEVNULL, stdout=log,
                                 stderr=log, start_new_session=True)
            try:
                p.wait(timeout=rows.T + rows.GRACE)
                killed = False
            except subprocess.TimeoutExpired:
                killed = True
            seconds = time.time() - t0
            try:
                os.killpg(p.pid, signal.SIGKILL)   # the pair's z3s and Polygon's processes, whatever is left
            except OSError:
                pass
            p.wait()
        result = os.path.join(work, "result.json")
        if not os.path.exists(result):
            if killed:
                return "TIMEOUT", seconds, dict(more, note="killed at %g s" % (rows.T + rows.GRACE))
            with open(os.path.join(work, "log"), errors="replace") as f:
                tail = f.read().strip().splitlines()
            return "ERROR", seconds, dict(more, note="exit %s" % p.returncode + (": " + tail[-1][:200] if tail else ""))
        with open(result) as f:
            r = json.load(f)
        status = more["raw"] = r.get("status")
        if status == "NEQ":
            more["k"] = bound
            try:
                more["cex"] = inserts(r.get("cex") or {}, line["schema"], case_names.of_item(item))
            except (case_names.Unknown, OSError, KeyError, TypeError, AttributeError) as e:
                more["model"] = r.get("cex")
                more["note"] = "the counterexample is not written in the case file's names: %s" % rows.first(e)
            return "NEQ", seconds, more
        if status == "EQU":
            return "BOUNDED", seconds, dict(more, k=bound)
        if status == "TMO":
            return "TIMEOUT", seconds, more
        if status == "ERR":
            return "UNSUPPORTED" if r.get("refused") else "ERROR", seconds, dict(more, note=r.get("error") or "ERR, nothing logged")
        return "ERROR", seconds, dict(more, note="status %r: Polygon's search process died" % (status,))
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    rows.main(answer)
