# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The one record of a run: what one tool did with one pair, the harness's word apart from the tool's.

    {"set": "qed-cockroach", "case": "norm/55.sql", "tool": "qed",
     "status": "ok", "verdict": "EQ", "k": null, "said": "EQ",
     "seconds": 0.41, "wall_seconds": 0.93, "cpu_seconds": 0.88, "peak_kb": 181000,
     "cex": null, "changed": ["OID written as VARBINARY: r0 (a6)"], "note": "", "slot": "s03"}

`status` is the harness's word on the run of the pair:

    ok               the tool answered within the limit; `verdict` is its answer
    timeout          it had not answered at `t` seconds, or answered later (`said` has what it
                     said); a BOUNDED is the one answer that stands when it comes after `t`
    out-of-memory    the kernel killed a process in the slot for want of memory during the pair
    engine-refused   the engine the tool ran the pair on refuses one of the two queries as written (a
                     column or a table that does not exist); `note` has the engine's message
    crash            the tool failed: it ended without an answer, or with one that is no answer
    harness-error    the fault is this harness's: a driver that raised, or that ended twice on the pair
    not-applicable   the tool was not run on the pair: its exporter refused it, or the tool does
                     not read the pair's dialect; `note` has the reason

`verdict` is the tool's word, and null unless `status` is `ok`:

    EQ           equivalent
    EQ-UNORDERED the same rows the same number of times, and nothing about their order: a query
                 ends in an `ORDER BY` and the tool does not show the two results come in one
                 order. `more.order` has why: `one-side` (one query ends in an `ORDER BY`, the
                 other in none, where the suite compares no order), `differs` or `not-compared`
    NEQ          not equivalent; `cex` has its counterexample when it gave one
    BOUNDED      no counterexample up to `k` (what `k` counts differs by tool: README.md)
    UNKNOWN      it gave up
    UNSUPPORTED  it does not take the pair

`seconds` is the pair's time as the tool's driver counts it, which is what the limit is about;
`wall_seconds`, `cpu_seconds` and `peak_kb` are the kernel's, from the slot (drivers/rows.py).
`changed` is what the tool was told otherwise than the case file has it, in the exporter's words.
"""

STATUSES = ("ok", "timeout", "out-of-memory", "engine-refused", "crash", "harness-error", "not-applicable")
VERDICTS = ("EQ", "EQ-UNORDERED", "NEQ", "BOUNDED", "UNKNOWN", "UNSUPPORTED")
# The driver's words the limit cuts off. Not BOUNDED: a tool that searches bound after bound until
# its time is up answers when it is up, and its answer is of the bounds it finished.
LIMITED = ("EQ", "EQ-UNORDERED", "NEQ", "UNKNOWN", "UNSUPPORTED", "ENGINE-REFUSED")


def not_applicable(set_name, tool, case, reason):
    return {"set": set_name, "case": case, "tool": tool, "status": "not-applicable", "verdict": None, "k": None, "said": None,
            "seconds": None, "wall_seconds": None, "cpu_seconds": None, "peak_kb": None, "cex": None, "changed": [],
            "note": reason, "slot": None}


def of(set_name, tool, item, row, slot, t):
    """The record of a driver's row for an item (`item` has the pair's `changed`)."""
    said, seconds = row.get("verdict"), row.get("seconds")
    if row.get("died") or row.get("driver_error"):
        status = "harness-error"
    elif row.get("oom_kills"):
        status = "out-of-memory"
    elif said == "TIMEOUT" or (said in LIMITED and seconds is not None and seconds > t):
        status = "timeout"   # what it said after the limit, it had not said at the limit
    elif said in VERDICTS:
        status = "ok"
    elif said == "ENGINE-REFUSED":
        status = "engine-refused"
    else:
        status = "crash"
    rec = {"set": set_name, "case": item["case"], "tool": tool, "status": status,
           "verdict": said if status == "ok" else None, "k": row.get("k"), "said": said,
           "seconds": seconds, "wall_seconds": row.get("wall_seconds"), "cpu_seconds": row.get("cpu_seconds"),
           "peak_kb": row.get("peak_kb"), "cex": row.get("cex"), "changed": item.get("changed") or [],
           "note": row.get("note") or "", "slot": slot}
    known = set(rec) | {"oom_kills", "died", "driver_error"}
    more = {k: v for k, v in row.items() if k not in known}
    if more:
        rec["more"] = more   # what a driver adds of its tool's own: a bound's meaning, a raw status
    return rec


def problems(rec):
    """What is wrong with a record's shape, as words; [] for a good one."""
    out = []
    if rec.get("status") not in STATUSES:
        out.append(f"no status {rec.get('status')!r}")
    elif rec["status"] == "ok" and rec.get("verdict") not in VERDICTS:
        out.append(f"status ok with the verdict {rec.get('verdict')!r}")
    elif rec["status"] != "ok" and rec.get("verdict") is not None:
        out.append(f"a verdict with the status {rec['status']}")
    for key in ("set", "case", "tool"):
        if not isinstance(rec.get(key), str):
            out.append(f"no {key}")
    return out
