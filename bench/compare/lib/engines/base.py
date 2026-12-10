# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What every engine answers, and how an answer about one counterexample is reached.

An engine runs a case's schema, a counterexample's rows and the two queries, and reports an
`Evaluation`: how far it got, each query's rows, and its own comparison of the two results. This
module turns two evaluations, one with the rows stored in the order given and one in the reverse
order, into one of the outcomes below.

| outcome             | meaning                                                                    |
|---------------------|----------------------------------------------------------------------------|
| `differ`            | the two results differ as bags, or in their number of columns              |
| `differ-in-order`   | one bag, both queries end in an ORDER BY, and the two lists differ in both  |
|                     | stored orders alike                                                        |
| `equal`             | one bag (and, under two ORDER BYs, no difference the sorts decide)         |
| `breaks-constraint` | the engine refuses a row for a key, a NOT NULL or a CHECK, or a row refers |
|                     | to no parent row                                                           |
| `not-loadable`      | the rows are no rows of this schema: another table, a value of no such type |
| `schema-fails`      | the engine refuses the case's schema                                       |
| `query-fails`       | a query fails on the loaded rows, or runs past the time limit              |
| `incomparable`      | both run, and the engine cannot compare their columns (integer and text)   |
| `nondeterministic`  | a query's rows, or the comparison, change with the order the rows are      |
|                     | stored in: the counterexample confirms nothing                             |

Only `differ` says the pair is not equivalent on the engine. The two stored orders are a probe:
they catch a LIMIT with no ORDER BY, or a sort with ties, where the engine reads a table in the
order its rows went in. They prove nothing about a query that passes.

A FOREIGN KEY is checked by a query once every row is in, so rows may come in any order. A
reference is not checked when neither query names its parent table and that table has no CHECK
and no reference of its own: such a parent can always be given the rows its children need, and a
tool that leaves the table empty has said nothing false. (This is the rule of `replay_cex.py` in
`bench/verieql-comparison/`.)
"""
import collections
from dataclasses import dataclass, field

from .. import sqltext

OUTCOMES = ("differ", "differ-in-order", "equal", "breaks-constraint", "not-loadable", "schema-fails",
            "query-fails", "incomparable", "nondeterministic")


class EngineError(Exception):
    """The engine itself is not usable: no binary, no server, another version than asked for."""


@dataclass
class Reference:
    """One FOREIGN KEY after the rows are in: how many child rows have no parent row."""
    child: str
    parent: str
    guarded: bool   # the parent table has a CHECK or a reference of its own
    orphans: int


@dataclass
class Evaluation:
    """How far the engine got with one schema, one list of rows and the two queries."""
    stage: str                 # "schema" | "load" | "query" | "done": the first three name what failed
    code: str = ""             # the engine's error code, where it has one
    error: str = ""            # the first line of its message
    constraint: bool = False   # a failed load broke a constraint (not: the rows are of no such table or type)
    which: int = 0             # the query that failed, 1 or 2
    references: list = field(default_factory=list)
    rows: tuple = ((), ())     # each query's rows, in the order returned, each one hashable
    comparison: str = ""       # "equal" | "differ" | "incomparable" | "columns"
    detail: str = ""


def check_witness(case, witness):
    """The witness as single INSERT statements, or a ValueError saying which one is not."""
    out = []
    for i, text in enumerate(witness, 1):
        try:
            st = sqltext.single(text, case.lexer)
        except ValueError as e:
            raise ValueError(f"row {i}: {e}") from None
        if sqltext.first_words(st, case.lexer, 1) != ["insert"]:
            raise ValueError(f"row {i}: not an INSERT")
        out.append(st)
    return out


def _unchecked(case, ref):
    return not ref.guarded and not sqltext.mentions(case.text(), ref.parent)


def _failure(ev):
    """The outcome of an evaluation that did not finish."""
    if ev.stage == "schema":
        return "schema-fails", ev.error
    if ev.stage == "load":
        return ("breaks-constraint" if ev.constraint else "not-loadable"), ev.error
    return "query-fails", (f"query {ev.which}: " if ev.which else "") + ev.error


def _orphans(case, ev):
    bad = [r for r in ev.references if r.orphans and not _unchecked(case, r)]
    if bad:
        r = bad[0]
        return f"{r.orphans} row{'s' if r.orphans != 1 else ''} of {r.child} refer to no row of {r.parent}"
    return None


def judge(session, case, witness):
    """{"outcome", "detail"} for one counterexample: `witness` is a list of INSERT statements."""
    try:
        rows = check_witness(case, witness)
    except ValueError as e:
        return {"outcome": "not-loadable", "detail": str(e)}
    a = session.evaluate(case, rows)
    if a.stage != "done":
        outcome, detail = _failure(a)
        return {"outcome": outcome, "detail": detail}
    orphans = _orphans(case, a)
    if orphans:
        return {"outcome": "breaks-constraint", "detail": orphans}
    skipped = sorted({r.parent for r in a.references if r.orphans and _unchecked(case, r)})
    note = f"; references to {', '.join(skipped)} not checked: neither query reads it" if skipped else ""
    sizes = f"{len(a.rows[0])} and {len(a.rows[1])} rows"

    b = session.evaluate(case, list(reversed(rows)))
    if b.stage != "done":
        return {"outcome": "nondeterministic",
                "detail": f"with the rows stored in reverse: {_failure(b)[0]}, {_failure(b)[1]}"}
    for i in (0, 1):
        if collections.Counter(a.rows[i]) != collections.Counter(b.rows[i]):
            return {"outcome": "nondeterministic",
                    "detail": f"query {i + 1} returns other rows when the rows are stored in reverse"}
    if a.comparison != b.comparison:
        return {"outcome": "nondeterministic",
                "detail": f"{a.comparison} as given, {b.comparison} with the rows stored in reverse"}

    if a.comparison == "columns":
        return {"outcome": "differ", "detail": (a.detail or "results of different numbers of columns") + note}
    if a.comparison == "incomparable":
        return {"outcome": "incomparable", "detail": a.error + note}
    if a.comparison == "differ":
        return {"outcome": "differ", "detail": sizes + (f", {a.detail}" if a.detail else "") + note}

    # one bag: is there a difference of order that both sorts decide?
    detail = sizes
    if all(sqltext.outermost_order_by(q, case.lexer) for q in case.queries) and a.rows[0] != a.rows[1]:
        if collections.Counter(a.rows[0]) != collections.Counter(a.rows[1]):
            detail += "; order not compared: equal values are printed differently"
        elif a.rows[0] == b.rows[0] and a.rows[1] == b.rows[1]:
            return {"outcome": "differ-in-order", "detail": sizes + ", one bag, two orders" + note}
        else:
            detail += "; the order differs only where a sort leaves it open"
    return {"outcome": "equal", "detail": detail + note}


def first_line(text):
    lines = [l for l in (text or "").strip().splitlines() if l.strip()]
    return lines[0].strip() if lines else ""
