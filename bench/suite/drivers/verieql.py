#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""VeriEQL (He et al., OOPSLA 2024) on the lines the suite's export/to_verieql.py writes.

    $VERIEQL_PY -I drivers/verieql.py IN.jsonl OUT.jsonl

An item's `line` is what VeriEQL's own runner reads from a benchmark file: `index`, `schema`,
`constraint` and `pair`. Each pair is one call of VeriEQL's own
`parallel.cli_within_timeout.process_ends_with_max_timeout`, unchanged: the bound goes 1, 2, ...
in a fresh process each, until a bound is not EQU or `T` seconds have passed since the first
bound started. The call is made in a process forked from this one, which has VeriEQL loaded, in
a session of its own, and what is left of it is killed at `T + grace`.

The answer is joined to the pair by more than its place: the call is made for one pair and its
answer comes back on that call's own pipe, and the answer's `index` and `pair` must be the
line's, or the row is an ERROR that says so.

    VeriEQL's last state           the row
    NEQ                            NEQ, k the bound of the counterexample, cex its rows
    TMO after k >= 1 bounds EQU    BOUNDED k: no counterexample with up to k rows a table
    TMO at bound 1                 TIMEOUT
    NSE, NIE, SYN                  UNSUPPORTED (not supported, not implemented, its parser)
    UNK                            UNKNOWN
    OTE, OOM, anything else        ERROR

`raw` is the last state, `states` all of them, and `tool_seconds` the seconds around VeriEQL's
call alone; `seconds` also has the fork and the queue VeriEQL's runner makes for a pair.

VeriEQL writes its counterexample as SQL in its own spelling of the schema (upper case, a
BOOLEAN as an integer). `cex` has its INSERTs with the tables named as the case file names them
and a 0 or 1 in a BOOLEAN column as FALSE or TRUE; where that cannot be done `cex` is null,
`model` has VeriEQL's INSERTs as written, and `note` says why.
"""
import json
import math
import multiprocessing as mp
import os
import re
import shutil
import signal
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import case_names   # noqa: E402
import rows         # noqa: E402

T = int(rows.T) if float(rows.T).is_integer() else rows.T
cli = None   # VeriEQL's parallel.cli_within_timeout, once load() has imported it


def load():
    """Import VeriEQL from its checkout ($VERIEQL_DIR, config.sh), as its own runner is started there."""
    global cli
    sys.argv[1:] = [os.path.abspath(a) for a in sys.argv[1:]]   # the working directory becomes VeriEQL's
    sys.dont_write_bytecode = True
    os.environ["TQDM_DISABLE"] = "1"
    sys.path.insert(0, os.environ["VERIEQL_DIR"])
    os.chdir(os.environ["VERIEQL_DIR"])
    mp.set_start_method("fork", force=True)   # as on Linux, where VeriEQL was evaluated
    argv = sys.argv
    # VeriEQL's module reads its command line when it is imported; nothing of it is used but the defaults
    sys.argv = ["cli_within_timeout", "-f", os.devnull, "-t", str(int(math.ceil(rows.T))), "-c", "1", "-o", os.devnull]
    try:
        import parallel.cli_within_timeout as module
    finally:
        sys.argv = argv
    cli = module


UNSUPPORTED = ("NSE", "NIE", "SYN")
INSERT = re.compile(r"(?is)\s*INSERT\s+INTO\s+(%s)\s+VALUES\s*\((.*)\)\s*$" % case_names.NAME)


def call(line, conn, work):
    """In a process of the pair's own: VeriEQL's call, and its answer down the pipe."""
    os.setsid()
    os.environ["TMPDIR"] = tempfile.tempdir = work   # what the pair's processes write (the manager's socket) goes with the pair
    try:
        manager = mp.Manager()   # as VeriEQL's own runner: a queue of a manager's a pair
        queue = manager.Queue()
        t0 = time.time()
        out = cli.process_ends_with_max_timeout(
            index=line["index"], schema=line["schema"], constraint=line.get("constraint"), query1=line["pair"][0],
            query2=line["pair"][1], max_bound_size=cli.args.bound_size, states=None, time_cost=None, timeout=T, queue=queue)
        out["wall"] = round(time.time() - t0, 6)
        manager.shutdown()
        conn.send(json.dumps(out, default=str))
    except BaseException as e:   # VeriEQL's call raised: said, not lost with the process
        conn.send(json.dumps({"raised": "%s: %s" % (type(e).__name__, rows.first(e))}))
    finally:
        conn.close()
        os._exit(0)


def inserts(text, line, names):
    """VeriEQL's counterexample (CREATE TABLEs and INSERTs, as SQL) as INSERTs in the case file's names."""
    types = {t.lower(): list(cols.values()) for t, cols in (line.get("schema") or {}).items()}
    out = []
    for statement in text.split(";\n"):
        statement = statement.strip().rstrip(";")
        if not statement.upper().startswith("INSERT"):
            continue
        m = INSERT.match(statement)
        if not m:
            raise case_names.Unknown("an INSERT of VeriEQL's that is not `INSERT INTO t VALUES (…)`")
        values = case_names.values(m.group(2))
        mine = types.get(case_names.fold(m.group(1)), [])
        if len(mine) == len(values):   # VeriEQL reads a BOOLEAN as an integer and writes 0 and 1
            values = [{"0": "FALSE", "1": "TRUE"}.get(v, v) if str(ty).upper() == "BOOLEAN" else v for v, ty in zip(values, mine)]
        out.append(names.insert(m.group(1), None, values))
    return out


def written(text):
    return [s.strip().rstrip(";") for s in text.split(";\n") if s.strip().upper().startswith("INSERT")]


def answer(item):
    line = item["line"]
    t0 = time.time()
    recv, send = mp.Pipe(duplex=False)
    work = tempfile.mkdtemp(prefix="verieql-")
    proc = mp.Process(target=call, args=(line, send, work))
    proc.start()
    send.close()
    said = None
    try:
        if recv.poll(rows.T + rows.GRACE):
            try:
                said = json.loads(recv.recv())
            except (EOFError, OSError):
                said = {"ended": True}
    finally:
        seconds = time.time() - t0
        try:   # the pair's bound, the manager, whatever is left
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            pass
        proc.kill()
        proc.join()
        recv.close()
        shutil.rmtree(work, ignore_errors=True)
    if said is None:
        return "TIMEOUT", seconds, {"note": "killed at %g s" % (rows.T + rows.GRACE), "raw": None}
    if "ended" in said:
        return "ERROR", seconds, {"note": "VeriEQL's process ended without an answer (exit %s)" % proc.exitcode, "raw": None}
    if "raised" in said:
        return "ERROR", seconds, {"note": "VeriEQL's call raised %s" % said["raised"], "raw": None}
    if said.get("index") != line["index"] or said.get("pair") != list(line["pair"]):
        return "ERROR", seconds, {"note": "VeriEQL's answer is for another pair than the one it was handed (index %r)" % (said.get("index"),),
                                  "raw": None, "driver_error": True}
    states = said.get("states") or []
    last = states[-1] if states else None
    lead = 0
    while lead < len(states) and states[lead] == "EQU":
        lead += 1
    more = {"raw": last, "states": states, "tool_seconds": said.get("wall"), "note": said.get("err") or ""}
    if last == "NEQ":
        more["k"] = len(states)
        text = said.get("counterexample")
        if not text:
            more["note"] = "NEQ without a counterexample"
        else:
            try:
                more["cex"] = inserts(text, line, case_names.of_item(item))
            except (case_names.Unknown, OSError, KeyError) as e:
                more["model"] = written(text)
                more["note"] = "the counterexample is not written in the case file's names: %s" % rows.first(e)
        return "NEQ", seconds, more
    if last == "TMO":
        if lead >= 1:
            more["k"] = lead
            return "BOUNDED", seconds, more
        return "TIMEOUT", seconds, more
    if last in UNSUPPORTED:
        return "UNSUPPORTED", seconds, more
    if last == "UNK":
        return "UNKNOWN", seconds, more
    if not more["note"]:
        more["note"] = "VeriEQL's state %s" % last
    return "ERROR", seconds, more


if __name__ == "__main__":
    load()
    rows.main(answer)
