# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""From a set of the benchmark suite to what one tool is handed for each of its pairs.

The suite's exporters are the adapters: `export/to_TOOL.py` writes a set's case files as the
tool's own input, and `export.jsonl` beside it says for every pair what the tool is told
otherwise than the case file has it (`changed`), or why the pair was refused. Nothing here
changes a pair: an item is the exporter's output for one pair, cut out of the exporter's files.

    applicable, not_applicable = items.of(suite, set_name, tool, out_dir)

`applicable` is one item a pair, `{"case": path under cases/, "changed": [...], ...}` and what
the tool's driver reads (below); `not_applicable` is `{"case", "reason"}` for every other pair
of the set. A tool with no exporter reads the case files, and its table of dialects (`reads`
in tools.toml) says which: an item is then `{"case", "path", "dialect", "as"}`.

With `as_written` the exporter is asked to hand over a pair in a dialect its tool does not read
too, with the text as it is (its `--as-written`), and says so in `changed`. That is for a run of a
selection of the suite, whose pairs are one text for every engine.
"""
import json
import os
import re
import subprocess
import sys


class Failed(Exception):
    """An exporter that did not run, or wrote something this file cannot read."""


def lines(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def text(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


def case_files(set_dir):
    """The set's pairs, as paths under cases/: the manifest's, in its order."""
    manifest = os.path.join(set_dir, "manifest.jsonl")
    if os.path.exists(manifest):
        return [row["path"] for row in lines(manifest)]
    cases = os.path.join(set_dir, "cases")
    return sorted(os.path.relpath(os.path.join(d, f), cases) for d, _, fs in os.walk(cases) for f in fs if f.endswith(".sql"))


def dialect(path):
    """The dialect a case file's header names; PostgreSQL where it names none (the suite's FORMAT.md)."""
    with open(path, encoding="utf-8") as f:
        for line in f:
            m = re.match(r"-- dialect:\s*([a-z]+)\s*$", line)
            if m:
                return m.group(1)
            if line.strip() and not line.startswith("--"):
                break
    return "postgres"


def export(suite, set_name, exporter, out, as_written=False):
    """Run the suite's exporter over the set, once: a finished export is kept."""
    done = os.path.join(out, "export.done")
    if os.path.exists(done):
        return
    os.makedirs(out, exist_ok=True)
    cmd = [sys.executable, "-I", os.path.join(suite, "export", exporter), os.path.join(suite, "sets", set_name, "cases"), "--out", out]
    if as_written:
        cmd.append("--as-written")
    p = subprocess.run(cmd, cwd=suite, stdin=subprocess.DEVNULL, capture_output=True, text=True)
    if p.returncode != 0 or not os.path.exists(os.path.join(out, "export.jsonl")):
        raise Failed(f"{exporter} on {set_name}: exit {p.returncode}: {p.stderr.strip()[-600:]}")
    with open(done, "w") as f:
        f.write(p.stderr)


# ---- one function an exporter's layout: (the export's directory, its export.jsonl rows that were exported) -> items


def _lines(out, exported):
    """`pairs.jsonlines`, a line a pair: VeriEQL, Polygon, SQLWitness, ParSEval."""
    rows = lines(os.path.join(out, "pairs.jsonlines"))
    return [{"line": rows[r["position"]]} for r in exported]


def _files(out, exported):
    """`cases/**.sql`, a file a pair: QED."""
    return [{"text": text(os.path.join(out, "cases", r["case"]))} for r in exported]


def _sqlsolver(out, exported):
    """A directory a schema, with line i of `sql1.sql` and `sql2.sql` a pair: SQLSolver."""
    groups, by_position = {}, {r["position"]: r for r in lines(os.path.join(out, "pairs.jsonl"))}
    got = []
    for r in exported:
        p = by_position[r["position"]]
        g = p["group"]
        if g not in groups:
            groups[g] = tuple(text(os.path.join(out, g, name)) for name in ("sql1.sql", "sql2.sql", "schema.sql"))
        a, b, schema = groups[g]
        got.append({"sql1": a.split("\n")[p["line"]], "sql2": b.split("\n")[p["line"]], "schema": schema})
    return got


def statements(sql):
    """A file's statements as SQLution's wrapper of ours cuts them (sqleq.SqlutionCli.statements):
    at `;` outside comments, strings and quoted names."""
    out, cur, i, n = [], [], 0, len(sql)

    def add():
        s = "".join(cur).strip()
        if s:
            out.append(s)
        cur.clear()
    while i < n:
        ch = sql[i]
        if ch == "-" and sql[i + 1:i + 2] == "-":
            while i < n and sql[i] != "\n":
                i += 1
            cur.append("\n")
        elif ch == "/" and sql[i + 1:i + 2] == "*":
            end = sql.find("*/", i + 2)
            i = n if end < 0 else end + 1
            cur.append(" ")
        elif ch in "'\"`":
            j = i + 1
            while j < n:
                d = sql[j]
                if d == "\\" and ch == "'":
                    j += 2
                    continue
                if d == ch:
                    if sql[j + 1:j + 2] == ch:
                        j += 2
                        continue
                    break
                j += 1
            cur.append(sql[i:min(j + 1, n)])
            i = j
        elif ch == ";":
            add()
        else:
            cur.append(ch)
        i += 1
    add()
    return out


def sqlution_file(schema, q0, q1):
    """(the file SQLution's wrapper reads, why the wrapper would not hand SQLution the exporter's
    text or None). The wrapper reads a case file and writes a schema for SQLution from it; of a
    schema that is already SQLution's it changes nothing, but for the cases named here."""
    file = schema.rstrip().rstrip(";") + ";\n" + q0 + ";\n" + q1 + ";\n"
    want = statements(schema)
    why = None
    if '"' in schema:
        why = 'a " in the schema, which the wrapper writes as a backtick'
    elif re.search(r"(?i)\bVARCHAR\b(?!\s*\()", schema):
        why = "a VARCHAR of no length in the schema, which the wrapper writes as TEXT"
    elif re.search(r"(?i),\s*(?:CONSTRAINT\s+`(?:[^`]|``)*`\s+)?CHECK\s*\(", schema):
        why = "a CHECK in the schema, which the wrapper leaves out"
    elif any(s[:6].lower() != "create" for s in want):
        why = "a statement of the schema that is no CREATE"
    elif statements(file) != want + [q0.strip(), q1.strip()] or q0[:6].lower() == "create" or q1[:6].lower() == "create":
        why = "the wrapper cuts the file into other statements than the schema's and the two queries"
    return file, why


def _sqlution(out, exported):
    """Line i of `query0.sql` and `query1.sql`, and the schema `db_ids.txt` names: SQLution."""
    q0, q1 = (text(os.path.join(out, name)).split("\n") for name in ("query0.sql", "query1.sql"))
    ids = text(os.path.join(out, "db_ids.txt")).split("\n")
    schemas, got = {}, []
    for r in exported:
        i = r["position"]
        if ids[i] not in schemas:
            schemas[ids[i]] = text(os.path.join(out, "schemas", ids[i] + ".sql"))
        file, why = sqlution_file(schemas[ids[i]], q0[i], q1[i])
        got.append({"text": file, **({"said": [f"SQLution's wrapper reads the exporter's text otherwise: {why}"]} if why else {})})
    return got


def _spes(out, exported):
    """`pairs.json`, SPES's list of `{"name", "q1", "q2"}`."""
    pairs = json.loads(text(os.path.join(out, "pairs.json")))
    return [{"pair": pairs[r["position"]]} for r in exported]


def _lasso(out, exported):
    """`queries.json` and `schemas.json`, a benchmark directory of LASSO's. An item holds what
    LASSO's own experiments/evaluate_lasso.py picks for a pair: the schema's `ddl_postgres` for
    PostgreSQL and its `ddl` otherwise, the gold query, the one prediction, and the engine."""
    queries = json.loads(text(os.path.join(out, "queries.json")))
    schemas = json.loads(text(os.path.join(out, "schemas.json")))
    got = []
    for r in exported:
        q = queries[r["position"]]
        entry = schemas[q["schema_id"]]
        ddl = (entry.get("ddl_postgres") or entry.get("ddl", "")) if q["dialect"] == "postgres" else entry.get("ddl", "")
        (prediction,) = q["predictions"]
        got.append({"line": {"ddl": ddl, "gold": q["gold_sql"], "pred": prediction["prediction_sql"], "dialect": q["dialect"]}})
    return got


LAYOUTS = {"lines": _lines, "files": _files, "sqlsolver": _sqlsolver, "sqlution": _sqlution, "spes": _spes, "lasso": _lasso}


def of(suite, set_name, tool, out, as_written=False):
    """(the items of `set_name` for a tool of tools.toml, the pairs that are not applicable)."""
    set_dir = os.path.join(suite, "sets", set_name)
    cases = case_files(set_dir)
    if not tool.get("exporter"):   # the tool reads the case files
        reads, applicable, not_applicable = tool["reads"], [], []
        for case in cases:
            path = os.path.join(set_dir, "cases", case)
            written = dialect(path)
            if written in reads:
                said = [] if reads[written] == written else [f"written in {written} and read as {reads[written]}"]
                applicable.append({"case": case, "changed": said, "path": path, "dialect": written, "as": reads[written]})
            else:
                not_applicable.append({"case": case, "reason": f"written in {written}, a dialect the tool does not read"})
        return applicable, not_applicable
    export(suite, set_name, tool["exporter"], out, as_written)
    log = lines(os.path.join(out, "export.jsonl"))
    exported = [r for r in log if r.get("exported")]
    try:
        payloads = LAYOUTS[tool["items"]](out, exported)
    except (KeyError, IndexError, OSError, ValueError) as e:
        raise Failed(f"{tool['exporter']} on {set_name}: its output does not read as `{tool['items']}`: {type(e).__name__}: {e}")
    applicable = [{"case": r["case"], "changed": list(r.get("changed") or []) + p.pop("said", []), **p} for r, p in zip(exported, payloads)]
    not_applicable = [{"case": r["case"], "reason": r.get("refused") or "refused by the exporter"} for r in log if not r.get("exported")]
    seen = {r["case"] for r in log}
    if len(seen) != len(log) or seen != set(cases):
        raise Failed(f"{tool['exporter']} on {set_name}: export.jsonl has {len(seen)} pairs and the set {len(cases)}")
    return applicable, not_applicable
