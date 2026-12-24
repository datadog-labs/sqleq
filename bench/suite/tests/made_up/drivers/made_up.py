#!/usr/bin/env python3
# Unless explicitly stated otherwise all files in this repository are licensed under the
# Apache License Version 2.0.
# This product includes software developed at Datadog (https://www.datadoghq.com/).
# Copyright 2026-Present Datadog, Inc.

"""The driver of the tests' tool, which is no tool: a pair's first query says what happens.

    python3 -I made_up.py [cases|absent] IN.jsonl OUT.jsonl

    SELECT 'EQ' ...          the verdict of that name (NEQ comes with a counterexample, BOUNDED with k = 3)
    SELECT 'slow' ...        EQ, later than the limit
    SELECT 'raise' ...       the driver raises
    SELECT 'die' ...         the driver ends at the pair, every time
    SELECT 'die-once' ...    the driver ends at the pair the first time, and says EQ the second
    SELECT 'hang' ...        the driver never answers

With `cases` an item names a case file (a tool with no exporter); with `absent` the driver ends
before its first pair. Every pair it reaches is noted in $MADE_UP_LOG.
"""
import os
import re
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "drivers"))
import rows   # noqa: E402

MODE = sys.argv.pop(1) if len(sys.argv) == 4 else ""
if MODE == "absent":
    sys.exit("made_up.py: this tool is not installed")


def first_query(item):
    if MODE == "cases":
        with open(item["path"]) as f:
            return [line for line in f.read().splitlines() if line.strip() and not line.startswith("--")][-2]
    return item["line"]["q1"]


def answer(item):
    t0 = time.time()
    word = re.search(r"'([A-Za-z-]+)'", first_query(item)).group(1)
    log = os.environ.get("MADE_UP_LOG")
    if log:
        with open(log, "a") as f:
            f.write("%s %s %s\n" % (os.environ.get("SUITE_TOOL"), os.environ.get("SUITE_SLOT"), item["case"]))
    if word == "die-once" and not os.path.exists("died-once"):
        open("died-once", "w").close()
        os._exit(7)
    if word == "die":
        os._exit(7)
    if word == "hang":
        time.sleep(3600)
    if word == "raise":
        raise RuntimeError("the made-up driver was asked to raise")
    if word == "slow":
        time.sleep(rows.T + 0.2)
    verdict = "EQ" if word in ("slow", "die-once") else word
    more = {"cex": ["INSERT INTO t VALUES (1)"]} if verdict == "NEQ" else {"k": 3} if verdict == "BOUNDED" else {}
    return verdict, time.time() - t0, more


if __name__ == "__main__":
    rows.main(answer)
