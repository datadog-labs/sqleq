# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""What every driver reads its pairs from and writes its answers with.

A driver is a program of its own, under its tool's interpreter:

    <python> -I drivers/TOOL.py IN.jsonl OUT.jsonl

IN has one JSON object a pair, in the order to answer them: `case` (the pair's path under the
set's `cases/`) and what the tool is handed. The driver answers one pair at a time and writes
one row a pair to OUT, in that order, the moment the pair is answered:

    {"case": "norm/55.sql", "verdict": "EQ", "seconds": 0.41, "k": null, "cex": null, "note": ""}

`verdict` is the tool's word: EQ, EQ-UNORDERED (the same rows, and nothing about their order),
NEQ, BOUNDED (no counterexample up to `k`), UNKNOWN (it gave up), UNSUPPORTED (it does not take
the pair), ENGINE-REFUSED (the engine it runs the pair on refuses one of the two queries as
written), TIMEOUT, or ERROR (it failed). `seconds` is the
pair's time as the driver counts it, which is what the limit is about; `cex` is a counterexample
as INSERT statements, or what the tool gave where it gave no statements.

`Rows.emit` adds what the kernel measured between this row and the one before it (or `mark()`,
which a driver calls when its warm-up is over):

    wall_seconds  the clock
    cpu_seconds   the CPU time of everything in the slot's cgroup
    peak_kb       the cgroup's peak memory
    oom_kills     processes the kernel killed in the cgroup for want of memory

The last three are null outside a slot's cgroup ($SUITE_CGROUP), where the counters would be
other programs' too, and `peak_kb` is null on a kernel that cannot start the peak afresh (before
Linux 6.12). This file is Python's standard library and nothing else, and no newer than 3.8:
it is imported by drivers that run under a tool's own interpreter.
"""
import json
import os
import sys
import time

VERDICTS = ("EQ", "EQ-UNORDERED", "NEQ", "BOUNDED", "UNKNOWN", "UNSUPPORTED", "ENGINE-REFUSED", "TIMEOUT", "ERROR")
T = float(os.environ.get("T", "10"))                 # seconds a pair
GRACE = float(os.environ.get("SUITE_GRACE", "5"))    # seconds past T before a pair is killed


def items(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def first(text, width=300):
    """The first line of a message, cut short: a row is one line."""
    text = str(text).strip()
    return text.splitlines()[0][:width] if text else ""


class Rows:
    def __init__(self, path):
        self.out = open(path, "a", encoding="utf-8")
        self.cgroup = os.environ.get("SUITE_CGROUP") or None
        self.peak = None
        if self.cgroup:
            try:   # a write to memory.peak starts the peak afresh for this descriptor (Linux 6.12)
                self.peak = open(self.cgroup + "/memory.peak", "r+")
                self.peak.write("reset\n")
                self.peak.flush()
            except OSError:
                self.peak = None
        self.mark()

    def _field(self, name, key):
        if not self.cgroup:
            return None
        try:
            with open(self.cgroup + "/" + name) as f:
                for line in f:
                    k, _, v = line.partition(" ")
                    if k == key:
                        return int(v)
        except (OSError, ValueError):
            pass
        return None

    def _peak(self, reset):
        if self.peak is None:
            return None
        try:
            self.peak.seek(0)
            kb = int(self.peak.read().strip()) // 1024
            if reset:
                self.peak.seek(0)
                self.peak.write("reset\n")
                self.peak.flush()
            return kb
        except (OSError, ValueError):
            return None

    def mark(self):
        """The next row's measurements start here: a driver calls it when its warm-up is over."""
        self._peak(True)
        self.clock = time.monotonic()
        self.cpu = self._field("cpu.stat", "usage_usec")
        self.oom = self._field("memory.events", "oom_kill")

    def emit(self, case, verdict, seconds, k=None, cex=None, note="", **more):
        if verdict not in VERDICTS:
            raise ValueError("no verdict %r" % (verdict,))
        cpu, oom = self._field("cpu.stat", "usage_usec"), self._field("memory.events", "oom_kill")
        row = {"case": case, "verdict": verdict, "k": k, "seconds": None if seconds is None else round(seconds, 4),
               "cex": cex, "note": first(note)}
        row.update(more)
        row.update(wall_seconds=round(time.monotonic() - self.clock, 4),
                   cpu_seconds=None if cpu is None or self.cpu is None else round((cpu - self.cpu) / 1e6, 4),
                   peak_kb=self._peak(False),
                   oom_kills=None if oom is None or self.oom is None else oom - self.oom)
        self.out.write(json.dumps(row, ensure_ascii=False, default=str) + "\n")
        self.out.flush()
        self.mark()


def main(answer, setup=None):
    """A driver that answers a pair at a time: `answer(item) -> (verdict, seconds, more)`."""
    if len(sys.argv) != 3:
        sys.exit("usage: %s IN.jsonl OUT.jsonl" % sys.argv[0])
    todo = items(sys.argv[1])
    rows = Rows(sys.argv[2])
    if setup:
        setup(todo)
        rows.mark()
    for item in todo:
        t0 = time.time()
        try:
            verdict, seconds, more = answer(item)
        except Exception as e:   # the driver's own fault, not the tool's word
            verdict, seconds, more = "ERROR", time.time() - t0, {"note": "driver: %s: %s" % (type(e).__name__, first(e)), "driver_error": True}
        rows.emit(item["case"], verdict, seconds, **more)
