#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""sqleq's own rows: `sqleq-check` on a pair's case file, one of its axes a row of the results.

    python3 -I drivers/sqleq.py AXIS IN.jsonl OUT.jsonl     # AXIS: sqleq-solver | cvc5 | cvc5-bounded | fuzz

An item is `{"case", "path", "dialect", "as"}`: the case file in the suite, the dialect its
header names, and the dialect sqleq reads it as. A pair in a dialect sqleq-check has no reading
of (calcite, standard, cockroach, spark) is read as `as` says, with `--other-dialects-as`. One in
PostgreSQL, MySQL or SQLite is read by its own header.

**One sqleq-check a pair**, on a copy of the case file in a directory of the pair's own, with
the options ../../verieql-comparison/run_sqleq.sh gives it:

    sqleq-check --expect report-only --no-retry -q -t T -j 1 --axes frontend,AXIS --bin-dir $SQLEQ_BIN ... --jsonl ROW PAIR.sql

| AXIS         | more options                                              | the answer, of sqleq-check's row |
|--------------|-----------------------------------------------------------|----------------------------------|
| sqleq-solver | `--sqleq-solver-bin`, `--sqleq-solver-jobs 1`             | `s_bucket`: proved, proved-literal EQ; no-proof UNKNOWN; timeout; unsupported |
| cvc5         | `--cvc5-bin`, `-t` such that cvc5's own limit is T (T + 0.5) | `c_bucket`: proved, proved-literal EQ; model NEQ; no-proof, unknown UNKNOWN; timeout; unsupported |
| cvc5-bounded | the same, and `--cvc5-bound $CVC5_BOUND`                  | `b_bucket`: model NEQ; no-model BOUNDED; timeout or unknown with every database up to k >= 1 rows a table ruled out BOUNDED, else TIMEOUT or UNKNOWN; proved-literal EQ; unsupported |
| fuzz         | `--axes fuzz` alone: the fuzzer reads the pair itself; `--fuzz-budget $FUZZ_BUDGET` unless that is 0 | `f_verdict`: counterexample NEQ; counterexample-order NEQ or UNKNOWN (below); no-counterexample, no-counterexample-unordered UNKNOWN; timeout; error ENGINE-REFUSED, UNSUPPORTED or ERROR (below); any other word UNSUPPORTED |

**The fuzzer's budget.** Its fixed trials take a second or so of a pair's limit. With
`FUZZ_BUDGET` seconds (a setting of the run, below T) it goes on where those find no
counterexample, with further rounds of larger and of other tables, until the pair has had that
long, its server's start included: the rest of T is for a round's last statements and for the
server to stop in. A round changes the answer only by a counterexample, and the row's `further`
then names the round (`round 3 (12 rows, 40 trials)`): the fixed trials found none.
`FUZZ_BUDGET = "0"` runs the fixed trials alone.

A pair the frontend does not lower is UNSUPPORTED for the three provers (TIMEOUT or ERROR when the
frontend ran out of time or failed), with the frontend's reason in `note`. Anything else is ERROR.
sqleq-check's own word is `raw`.

**A proof of the rows alone.** Where a query ends in an `ORDER BY` and sqleq does not show the two
results come in one order, its proof's word ends in `-unordered` (`proved-unordered`,
`proved-literal-unordered`) and its row's `order` says why. The answer is
EQ-UNORDERED, a verdict of its own, whatever the reason: the same rows the same number of times,
and nothing about their order. `note` has the word and the reason, and `order` the reason alone
(`one-side`: one query ends in an `ORDER BY` and the other in none, where the suite compares no
order; `differs`, `not-compared`: both do). The fuzzer's `no-counterexample-unordered` is UNKNOWN,
as `no-counterexample` is.

**The same rows in another order.** The fuzzer's `counterexample-order` is an instance on which
the two queries returned the same rows, and one of them in an order the other's `ORDER BY` never
gives. By the same rule it is NEQ where both queries end in an `ORDER BY`, with the instance as
`cex`, and UNKNOWN under the reason `one-side`, where the suite compares no order.

**Sort keys in the plan.** Where the two queries sort by values they do not return, sqleq lowers
the pair with those values as columns (the row's `order` is `{"finding": "keys"}`). A proof of
that plan is a proof of the two lists, EQ. A cvc5 model of it is UNKNOWN: the two queries may
differ on it in a sort key alone, which is no difference in what they return.

**The fuzzer's `error`** is ENGINE-REFUSED where the engine refuses one of the two queries as
written (the row's `f_raw.engine_refused`), with the engine's message in `note`; UNSUPPORTED where
the fuzzer does not read the pair (`DECLINED`), with its reason; and ERROR for any other, such as
one the queries raise on the rows.

`seconds` is sqleq-check's count, as ../../verieql-comparison/compare.py reads it: the lowering
(`lower_wall`) and the axis's own time (`s_ms`, `c_ms`, `b_ms`); for the fuzzer its
process's time (`f_ms`), its database server's start included. The start of sqleq-check and of
the solver's process is not in it; it is in the row's `wall_seconds`. The pair is killed with all
it started at T + GRACE.

`k` of cvc5-bounded is the most rows a table the queries read holds: no database that small
tells the queries apart. It is there for BOUNDED alone; `bound` is the size sqleq-cvc5 got to,
whatever the answer.

A counterexample is `cex`, INSERT statements for the pair's tables as the case file spells them,
when it can be written as such for certain; else `cex` is null and `no_cex` says why. `model`
has it as sqleq wrote it, either way:

- cvc5's model, when sqleq-cvc5 calls it exact, by each column's type as the suite's reader
  (`$SUITE_SUITE/lib/ddl.py`) has it: integers, booleans and strings as they are, a number that
  is a fraction as a division, a DATE as day 0 (1970-01-01) plus its number, a TIME as so many
  seconds past midnight. A column of another type (a TIMESTAMP, say) leaves `cex` null.
- the fuzzer's `t=[(…); (…)]`, its literals as they are, unless it also names a clock or
  parameters: then rows alone are not the counterexample. Of a `counterexample-order` they are
  the instance that follows `order: …  |  `.
"""
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import rows   # noqa: E402

AXES = ("sqleq-solver", "cvc5", "cvc5-bounded", "fuzz")
READ = ("postgres", "mysql", "sqlite")   # the dialects sqleq-check reads by a file's own header
MOST_ROWS = 10000              # of a counterexample written as statements


# ---- a row of sqleq-check as an answer: ../../verieql-comparison/compare.py's reading


def _seconds(r, key, per):
    return (r.get("lower_wall") or 0) + float(r.get(key) or 0) / per


def unlowered(r):
    """The answer of a pair the frontend did not lower, or None for one it did."""
    if r.get("lowered"):
        return None
    status = r.get("status")
    verdict = {"refused": "UNSUPPORTED", "timeout": "TIMEOUT"}.get(status, "ERROR")
    kind, why = r.get("refuse_kind") or "", rows.first(r.get("message") or "")
    if kind and not why.startswith(kind + ":"):   # the message of a refusal mostly begins with its kind
        why = f"{kind}: {why}" if why else kind
    return verdict, r.get("lower_wall"), {"raw": f"frontend {status}", "note": why or f"not lowered: {status}"}


UNORDERED = "-unordered"   # of a word of sqleq-check's: the same rows, their order not shown the same


ROWS_ALONE = "EQ-UNORDERED"   # the verdict of such a proof: the same rows, and nothing about their order


def rows_alone(word, r):
    """(verdict, note, reason) of a proof whose word ends in `-unordered`, or None for any other word.

    The verdict is one of its own whatever the reason, and the reason goes with it (the row's
    `order`): the tables read it. The suite compares two results in order only where both queries
    end in an `ORDER BY`. Under the reason `one-side` one query does and the other does not, so
    the proof of the rows is all the suite asks of the pair; under any other reason both do, and
    the order is not shown."""
    if not isinstance(word, str) or not word.endswith(UNORDERED):
        return None
    order = r.get("order")
    reason = order.get("reason") if isinstance(order, dict) else None
    if reason == "one-side":
        return ROWS_ALONE, f"{word} (one-side): the same rows; one query alone ends in an ORDER BY, and the suite compares no order there", reason
    return ROWS_ALONE, f"{word} ({reason or 'no reason given'}): the same rows, their order not shown the same", reason


KEYED_MODEL = ("model of the plan with the pair's sort keys as columns (order: keys): "
               "the two queries may differ on it in a key alone")


def keyed(r):
    """Whether the row's plan carries the values the two queries sort by as columns (the finding
    `keys`). A proof of it is a proof of the two lists. A model of it is not an instance on which
    the pair's results differ: the two may differ there in a sort key alone."""
    order = r.get("order")
    return isinstance(order, dict) and order.get("finding") == "keys"


def ans_sqleq_solver(r):
    b = r.get("s_bucket")
    alone = rows_alone(b, r)
    if alone:
        return alone[0], _seconds(r, "s_ms", 1000), {"raw": b, "order": alone[2],
                                                     "note": "; ".join(x for x in (alone[1], r.get("s_note") or "") if x)}
    verdict = {"proved": "EQ", "proved-literal": "EQ", "no-proof": "UNKNOWN", "timeout": "TIMEOUT",
               "unsupported": "UNSUPPORTED"}.get(b, "ERROR")
    return verdict, _seconds(r, "s_ms", 1000), {"raw": b, "note": r.get("s_note") or ""}


def ans_cvc5(r):
    b, note = r.get("c_bucket"), r.get("c_note") or ""
    alone = rows_alone(b, r)
    if alone:
        return alone[0], _seconds(r, "c_ms", 1000), {"raw": b, "order": alone[2], "note": alone[1]}
    if b in ("proved", "proved-literal"):
        verdict = "EQ"
    elif b == "model" and keyed(r):
        verdict, note = "UNKNOWN", f"{KEYED_MODEL}; {note}"
    elif b == "model":
        verdict = "NEQ"
    elif b == "timeout" or note.startswith("TIMEOUT"):
        verdict = "TIMEOUT"
    elif b in ("no-proof", "unknown"):
        verdict = "UNKNOWN"
    elif b == "unsupported":
        verdict = "UNSUPPORTED"
    else:
        verdict = "ERROR"
    return verdict, _seconds(r, "c_ms", 1000), {"raw": b, "note": "" if verdict in ("EQ", "NEQ") else note}


def ans_bounded(r):
    b, raw = r.get("b_bucket"), r.get("b_raw")
    k = raw.get("bound") if isinstance(raw, dict) else None
    alone = rows_alone(b, r)
    if alone:
        return alone[0], _seconds(r, "b_ms", 1000), {"raw": b, "k": None, "bound": k, "order": alone[2], "note": alone[1]}
    note = r.get("b_note") or ""
    if b == "model" and keyed(r):
        verdict, note = "UNKNOWN", f"{KEYED_MODEL}; {note}"
    elif b == "model":
        verdict = "NEQ"
    elif b == "proved-literal":
        verdict = "EQ"
    elif b == "no-model":
        verdict = "BOUNDED"
    elif b in ("timeout", "unknown"):   # out of time, or cvc5 gave up, after ruling out every database up to k rows a table
        verdict = "BOUNDED" if (k or 0) >= 1 else ("TIMEOUT" if b == "timeout" else "UNKNOWN")
    elif b == "unsupported":
        verdict = "UNSUPPORTED"
    else:
        verdict = "ERROR"
    # `bound` is sqleq-cvc5's figure whatever the answer (of a model, the size it was found at)
    return verdict, _seconds(r, "b_ms", 1000), {"raw": b, "k": k if verdict == "BOUNDED" else None, "bound": k,
                                                "note": "" if verdict in ("EQ", "NEQ") else note}


ORDER_CEX = "counterexample-order"   # the fuzzer's: the same rows, as two lists


def fuzz_order(r):
    """The reason in the finding the fuzzer reports about the order of the pair's two lists."""
    order = (r.get("f_raw") or {}).get("order") if isinstance(r.get("f_raw"), dict) else None
    return order.get("reason") if isinstance(order, dict) else None


def order_instance(text):
    """The instance of the fuzzer's `order: <which list breaks which ORDER BY>  |  <the instance>`."""
    return text.partition("  |  ")[2] if text.startswith("order: ") else text


# How the fuzzer's reason begins where it does not read the pair: it cannot cut the text into
# statements, or finds other than two queries.
DECLINED = ("error: cannot cut ", "error: expected exactly 2 statements besides the DDL")


def fuzz_error(r):
    """The driver's word for the fuzzer's `error`, by who did not take the pair: the engine, the fuzzer or neither."""
    if isinstance(r.get("f_raw"), dict) and "engine_refused" in r["f_raw"]:
        return "ENGINE-REFUSED"
    # a pair the fuzzer does not read has no verdict line, and so no `f_raw`; a query can raise the same words
    declined = r.get("f_raw") is None and (r.get("f_note") or "").startswith(DECLINED)
    return "UNSUPPORTED" if declined else "ERROR"


def ans_fuzz(r):
    w = r.get("f_verdict")
    one_side = w == ORDER_CEX and fuzz_order(r) == "one-side"
    if w == "counterexample" or (w == ORDER_CEX and not one_side):
        verdict = "NEQ"
    elif w in ("no-counterexample", "no-counterexample" + UNORDERED) or one_side:
        verdict = "UNKNOWN"
    elif w == "timeout":
        verdict = "TIMEOUT"
    elif w in (None, "error"):
        verdict = fuzz_error(r)
    else:   # no-tables, no-schema, nondet-skip, not-comparable, param-misaligned, the gather rule's two: no answer about the pair
        verdict = "UNSUPPORTED"
    note = "" if verdict == "NEQ" else r.get("f_note") or ""
    if one_side:
        note = ("counterexample-order (one-side): the same rows in another order, where one query alone ends in an "
                "ORDER BY, and the suite compares no order there; " + note)
    elif verdict == "UNKNOWN":
        said = "no counterexample in the fuzzer's trials"
        if w.endswith(UNORDERED):   # it compared the rows alone: the fuzzer's own finding is in its `order`
            said += f", which compared the rows and not their order ({fuzz_order(r) or 'no reason given'})"
        note = "; ".join(x for x in (said, note) if x)
    more = {"raw": w, "note": note}
    further = r["f_raw"].get("further") if isinstance(r.get("f_raw"), dict) else None
    if further:   # the counterexample is a further round's, and not one of the fixed trials
        more["further"] = further
    return verdict, float(r.get("f_ms") or 0) / 1000, more


ANSWER = {"sqleq-solver": ans_sqleq_solver, "cvc5": ans_cvc5, "cvc5-bounded": ans_bounded, "fuzz": ans_fuzz}


def answer_of(axis, r):
    """(verdict, seconds, more) of sqleq-check's row `r` for the axis."""
    if axis != "fuzz":   # the fuzzer reads the pair itself
        early = unlowered(r)
        if early:
            return early
    return ANSWER[axis](r)


# ---- a counterexample as INSERT statements


INTEGER = {"INT", "INTEGER", "BIGINT", "SMALLINT", "TINYINT", "MEDIUMINT", "INT2", "INT4", "INT8"}
NUMBER = {"NUMERIC", "DECIMAL", "DEC", "FLOAT", "REAL", "DOUBLE", "DOUBLE PRECISION", "FLOAT4", "FLOAT8"}
TEXT = {"VARCHAR", "CHAR", "TEXT", "CHARACTER", "CHARACTER VARYING", "STRING", "TINYTEXT", "MEDIUMTEXT", "LONGTEXT"}
BOOLEAN = {"BOOLEAN", "BOOL"}
EPOCH = "1970-01-01"   # day 0 of a date in sqleq-cvc5


class NoStatements(Exception):
    """Why a counterexample is not written as INSERT statements."""


def tables_of(path, suite):
    """{a table's name in lower case: (its name as the case file spells it, [its columns' types])},
    read by the suite's own reader of a case's schema."""
    if not suite or not os.path.isdir(os.path.join(suite, "lib")):
        raise NoStatements("no suite to read the case's tables with ($SUITE_SUITE)")
    if suite not in sys.path:
        sys.path.insert(0, suite)
    try:
        from lib import casefile, ddl
        case = casefile.read(path)
        schema = ddl.read(case)
    except Exception as e:   # the suite's reader, on a file it does not read
        raise NoStatements(f"the case's tables are not read: {type(e).__name__}: {rows.first(e)}")
    out = {}
    for statement in case.schema:
        m = re.match(ddl.CREATE_TABLE, statement)
        if not m:
            continue
        name = ddl.unquote(m.group(1))
        if name.lower() in out:
            raise NoStatements(f"two tables named {name.lower()} but for their case")
        out[name.lower()] = (m.group(1), [c.type for c in schema.tables[name].columns])
    return out


def text_literal(chars, mysql):
    if mysql:   # MySQL reads a backslash in a string as an escape, and holds U+0000, which a statement spells \0
        chars = chars.replace("\\", "\\\\").replace("\0", "\\0")
    return "'" + chars.replace("'", "''") + "'"


# What SQLite reads as a number in a column declared a date, and stores as one: such a value is
# no row the SQLite dialect speaks of (docs/SOUNDNESS.md, "Typed rows").
_SQLITE_NUMBER = re.compile(r"[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?")
SQLITE_DATE = {"DATE", "DATETIME", "TIMESTAMP"}


def model_value(v, ty, mysql, sqlite=False):
    """One value of a cvc5 model as SQL, by its column's type."""
    if v is None:
        return "NULL"
    ty = ty.upper()
    if sqlite:
        # A plan in the SQLite dialect has integers and strings, and a column declared a date
        # holds a string. A float is of a type sqleq-cvc5 gives no value of.
        base = ty.split("(")[0].strip()
        quoted = len(v) >= 2 and v[0] == v[-1] == "'"
        if "INT" in base and re.fullmatch(r"-?\d+", v):
            return v
        if (base in TEXT or base in ("NVARCHAR", "CLOB")) and quoted:
            return text_literal(v[1:-1], False)
        if base in SQLITE_DATE and quoted:
            if _SQLITE_NUMBER.fullmatch(v[1:-1].strip()):
                raise NoStatements(f"the string {v[:40]} of a column declared {ty}, which SQLite stores as a number")
            return text_literal(v[1:-1], False)
        raise NoStatements(f"the value {v[:40]} of a column of the type {ty}")
    if ty in INTEGER and re.fullmatch(r"-?\d+", v):
        return v
    if ty in BOOLEAN and v in ("true", "false"):
        return v
    if ty in NUMBER and re.fullmatch(r"-?\d+(\.\d+)?", v):
        return v
    if ty in NUMBER and re.fullmatch(r"-?\d+/\d+", v):
        a, b = v.split("/")
        return f"({a} / {b})" if mysql else f"({a}::numeric / {b})"
    if ty in TEXT and len(v) >= 2 and v[0] == v[-1] == "'":   # sqleq-cvc5 writes the characters between two quotes, as they are
        return text_literal(v[1:-1], mysql)
    if ty == "DATE" and re.fullmatch(r"-?\d+", v):
        return f"DATE_ADD('{EPOCH}', INTERVAL {int(v)} DAY)" if mysql else f"(DATE '{EPOCH}' + {int(v)})"
    if ty == "TIME" and re.fullmatch(r"\d+", v) and int(v) < 86400:
        return f"SEC_TO_TIME({int(v)})" if mysql else f"(TIME '00:00:00' + {int(v)} * INTERVAL '1 second')"
    raise NoStatements(f"the value {v[:40]} of a column of the type {ty}")


def bare(name):
    """A table's name as a counterexample writes it, without the quotes it may be written in, in
    lower case: the names `tables_of` knows the case's tables by."""
    for q in ('"', "`"):
        if len(name) >= 2 and name[0] == q == name[-1]:
            name = name[1:-1].replace(q + q, q)
            break
    return name.lower()


def model_cex(model, tables, mysql, sqlite=False):
    """A cvc5 model, {"tables": [{"name", "rows": [[[value, ...], multiplicity], ...]}]}, as INSERTs."""
    out = []
    for t in model.get("tables") or []:
        if bare(t["name"]) not in tables:
            raise NoStatements(f"the model's table {t['name']} is none of the case's")
        spelled, types = tables[bare(t["name"])]
        for values, times in t["rows"]:
            if len(values) != len(types):
                raise NoStatements(f"{len(values)} values for the {len(types)} columns of {t['name']}")
            row = ", ".join(model_value(v, ty, mysql, sqlite) for v, ty in zip(values, types))
            if len(out) + int(times) > MOST_ROWS:
                raise NoStatements(f"more than {MOST_ROWS} rows")
            out += [f"INSERT INTO {spelled} VALUES ({row})"] * int(times)
    return out


# A table's name: bare, or in the quotes the fuzzer writes one in that needs them ("Dept", `Dept`).
_TABLE = re.compile(r"""\s*("(?:[^"]|"")+"|`(?:[^`]|``)+`|[^\s=\[\]()';,|"`]+)=\[""")
_BARE = re.compile(r"NULL|-?\d+(\.\d+)?([eE][-+]?\d+)?")


def _literal_end(text, i, mysql):
    """Where the literal that starts at `i` ends, or None when there is none the fuzzer writes."""
    if text.startswith("'", i):
        j = i + 1
        while j < len(text):
            if mysql and text[j] == "\\":
                j += 2
            elif text[j] == "'":
                if text.startswith("'", j + 1):
                    j += 2
                else:
                    return j + 1
            else:
                j += 1
        return None
    m = _BARE.match(text, i)
    return m.end() if m else None


def fuzz_tables(text, mysql):
    """sqleq-fuzz's `t=[(1,'a'); (2,NULL)]  u=[]` as [(table, [[literal, ...], ...])]."""
    i, out = 0, []
    while i < len(text.rstrip()):
        m = _TABLE.match(text, i)
        if not m:
            raise NoStatements("more than tables and their rows: " + rows.first(text[i:], 60))
        i, found = m.end(), []
        while not text.startswith("]", i):
            if not text.startswith("(", i):
                raise NoStatements("not rows: " + rows.first(text[i:], 60))
            i, row = i + 1, []
            while True:
                j = _literal_end(text, i, mysql)
                if j is None:
                    raise NoStatements("not a literal: " + rows.first(text[i:], 60))
                row.append(text[i:j])
                i = j + 1
                if text.startswith(")", j):
                    break
                if not text.startswith(",", j):
                    raise NoStatements("not a row: " + rows.first(text[j:], 60))
            found.append(row)
            if text.startswith("; ", i):
                i += 2
            elif not text.startswith("]", i):
                raise NoStatements("not rows: " + rows.first(text[i:], 60))
        i += 1
        out.append((m.group(1), found))
    return out


def fuzz_cex(text, tables, mysql):
    """The fuzzer's counterexample as INSERTs, its literals as it wrote them."""
    out = []
    for name, found in fuzz_tables(text, mysql):
        if bare(name) not in tables:
            raise NoStatements(f"the counterexample's table {name} is none of the case's")
        spelled, types = tables[bare(name)]
        for row in found:
            if len(row) != len(types):
                raise NoStatements(f"{len(row)} values for the {len(types)} columns of {name}")
            out.append(f"INSERT INTO {spelled} VALUES ({', '.join(row)})")
    if len(out) > MOST_ROWS:
        raise NoStatements(f"more than {MOST_ROWS} rows")
    return out


def counterexample(axis, r, item):
    """{"cex", "model"} (and "no_cex", why there are no statements) of a row that refutes."""
    mysql = item.get("as") == "mysql"
    if axis == "fuzz":
        model = r.get("f_note") or ""
    else:
        raw = r.get("c_raw" if axis == "cvc5" else "b_raw") or {}
        model = raw.get("model")
    try:
        if not model:
            raise NoStatements("sqleq-check's row has no counterexample")
        tables = tables_of(item["path"], os.environ.get("SUITE_SUITE"))
        if axis == "fuzz":   # of a counterexample in the order, the instance after the sentence that says so
            return {"cex": fuzz_cex(order_instance(model), tables, mysql), "model": model}
        if raw.get("model_exact") is False:
            # The driver's reason (`model_inexact`); one older than that field had a single reason.
            why = raw.get("model_inexact") or "it values a symbol that is no table"
            raise NoStatements(f"sqleq-cvc5 does not call the model exact: {why}")
        return {"cex": model_cex(model, tables, mysql, item.get("as") == "sqlite"), "model": model}
    except NoStatements as e:
        return {"cex": None, "model": model, "no_cex": str(e)}


# ---- the pair


def stop(proc):
    """End a pair's process and all it started: its process group, and whatever else is in its
    session (a tool may give what it starts a group of its own)."""
    if proc.poll() is None:   # its number is its own until it has been waited for
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            pass
    for name in os.listdir("/proc"):
        if name.isdigit():
            try:
                with open(f"/proc/{name}/stat") as f:
                    fields = f.read().rpartition(")")[2].split()
                if int(fields[3]) == proc.pid:   # its session
                    os.kill(int(name), signal.SIGKILL)
            except (OSError, ValueError, IndexError):
                pass
    proc.wait()


def need(env, name):
    if not env.get(name):
        raise KeyError(name)
    return env[name]


def cvc5_budget(t):
    """The `-t` at which cvc5's own limit is `t`, as every other solver has. sqleq-check sets that
    limit two graces short of its budget, a grace being a twentieth of the budget in whole
    milliseconds and between 0.05 and 0.25 s (`budget` in src/check/axes/cvc5.rs): t + 0.5 for a t
    of 4.5 s and more. The driver ends a row cvc5 does not come back on a grace after the limit,
    and the kill comes at the budget."""
    ms = round(t * 1000)
    if ms < 900:
        return (ms + 100) / 1000
    if ms >= 4500:
        return (ms + 500) / 1000
    return (20 * (ms // 18) + ms % 18) / 1000


def command(axis, env):
    """sqleq-check's command line for the axis, but for the pair."""
    bin_dir = need(env, "SQLEQ_BIN")
    limit, more = rows.T, []
    if axis == "sqleq-solver":
        more = ["--sqleq-solver-bin", os.path.join(bin_dir, "sqleq-solver"), "--sqleq-solver-jobs", "1"]
    elif axis in ("cvc5", "cvc5-bounded"):
        limit, more = cvc5_budget(rows.T), ["--cvc5-bin", os.path.join(bin_dir, "sqleq-cvc5")]
        if axis == "cvc5-bounded":
            more += ["--cvc5-bound", need(env, "CVC5_BOUND")]
    elif axis == "fuzz":
        budget = float(need(env, "FUZZ_BUDGET"))
        if not 0 <= budget < rows.T:
            raise ValueError(f"FUZZ_BUDGET is {budget:g}: the seconds the fuzzer goes on for, from 0 and below T ({rows.T:g})")
        if budget:   # and 0 for its fixed trials alone
            more = ["--fuzz-budget", f"{budget:g}"]
    axes = "fuzz" if axis == "fuzz" else f"frontend,{axis}"
    cmd = [os.path.join(bin_dir, "sqleq-check"), "--expect", "report-only", "--no-retry", "-q", "-t", f"{limit:g}", "-j", "1",
           "--axes", axes, "--bin-dir", bin_dir] + more
    return cmd


def main():
    if len(sys.argv) != 4 or sys.argv[1] not in AXES:
        sys.exit(f"usage: {sys.argv[0]} {'|'.join(AXES)} IN.jsonl OUT.jsonl")
    axis = sys.argv.pop(1)
    env = {k: v for k, v in os.environ.items() if v or k not in ("SQLEQ_PG_BIN", "SQLEQ_MYSQL_URL")}   # unset, not empty
    try:
        cmd = command(axis, env)
    except KeyError as e:
        sys.exit(f"sqleq.py: {e.args[0]} is not set")
    except ValueError as e:
        sys.exit(f"sqleq.py: {e}")
    if not os.path.isfile(cmd[0]):
        sys.exit(f"sqleq.py: no {cmd[0]}")

    def answer(item):
        work = tempfile.mkdtemp(prefix="sqleq-")
        try:
            pair, out = os.path.join(work, "pair.sql"), os.path.join(work, "row.jsonl")
            shutil.copyfile(item["path"], pair)
            os.mkdir(os.path.join(work, "tmp"))   # what sqleq-check and its solvers leave goes with the pair
            other = [] if item["dialect"] in READ else ["--other-dialects-as", item["as"]]
            t0 = time.time()
            with open(os.path.join(work, "log"), "w") as log:
                p = subprocess.Popen(cmd + other + ["--jsonl", out, pair], cwd=work, env={**env, "TMPDIR": os.path.join(work, "tmp")},
                                     stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
                try:
                    p.wait(timeout=rows.T + rows.GRACE)
                    killed = False
                except subprocess.TimeoutExpired:
                    killed = True
                seconds = time.time() - t0
                got = []
                if os.path.exists(out):
                    with open(out, encoding="utf-8") as f:
                        for line in f:
                            try:
                                got.append(json.loads(line))
                            except ValueError:
                                pass
                # A pair that answered is left to end by itself: what may still run is the fuzzer's
                # database server stopping, and one killed there leaves its shared memory behind.
                if killed or not got:
                    stop(p)
            if killed:
                return "TIMEOUT", seconds, {"raw": "killed", "note": f"killed at {rows.T + rows.GRACE:g} s"}
            if not got:
                with open(os.path.join(work, "log"), errors="replace") as f:
                    said = [line for line in f.read().splitlines() if line.strip()]
                return "ERROR", seconds, {"raw": "no row", "note": f"sqleq-check exit {p.returncode}: {said[-1] if said else 'it said nothing'}"}
            verdict, counted, more = answer_of(axis, got[0])
            more["note"] = (more.get("note") or "").replace(work + os.sep, "")   # the pair's own directory is no part of what was said
            if verdict == "NEQ":
                more.update(counterexample(axis, got[0], item))
            return verdict, seconds if counted is None else counted, more
        finally:
            shutil.rmtree(work, ignore_errors=True)

    rows.main(answer)


if __name__ == "__main__":
    main()
